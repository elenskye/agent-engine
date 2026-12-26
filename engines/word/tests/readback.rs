#![cfg(feature = "samples")]

mod common;

use engine_word::package::Package;
use engine_word::readback::{self, Kind, Options, Readback};
use engine_word::samples::{compare_doc, compare_para, compare_run, compare_table, v14_readback};
use engine_word::{Cancel, Document, Error};
use serde_json::{Value, json};

fn open(pkg: &Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn diff(a: &Package, b: &Package) -> Readback {
    readback::run(&open(a), &open(b), &Options::default(), &Cancel::new()).unwrap()
}

fn body(paras: &[&str]) -> Package {
    compare_doc(
        &paras
            .iter()
            .map(|s| compare_para("", &compare_run(s)))
            .collect::<String>(),
        &[],
    )
}

fn change_part(pkg: &Package, part: &str, f: impl FnOnce(String) -> String) -> Package {
    let mut new = pkg.clone();
    new.set(part, f(pkg.get_str(part).unwrap()).into_bytes());
    new
}

fn fixture(name: &str) -> Package {
    v14_readback()
        .into_iter()
        .find(|(n, _)| *n == name)
        .unwrap()
        .1
}

#[test]
fn one_character_reports_original_offset_and_text() {
    let a = body(&["原稿采用相同口径核对数据。"]);
    let b = body(&["原稿采用相同口径核对文件。"]);
    let out = diff(&a, &b);
    assert_eq!(out.text.len(), 1);
    assert_eq!(out.text[0].kind, Kind::Changed);
    assert_eq!(out.text[0].spans[0].at, 10);
    let c = diff(&body(&["报告共二节。"]), &body(&["报告共三节。"]));
    let span = &c.text[0].spans[0];
    assert_eq!(
        (span.at, span.before.as_str(), span.after.as_str()),
        (3, "二", "三")
    );
}

#[test]
fn whole_paragraph_size_shows_points_and_ooxml() {
    let a = fixture("readback-original");
    let b = fixture("readback-edited");
    let out = diff(&a, &b);
    let change = out
        .format
        .iter()
        .find(|f| f.para == 4)
        .unwrap()
        .changes
        .iter()
        .find(|c| c.prop == "size")
        .unwrap();
    assert_eq!((&*change.before, &*change.after), ("12 磅", "14 磅"));
    assert_eq!(
        (&*change.raw.before, &*change.raw.after),
        ("sz=24", "sz=28")
    );
    assert_eq!(change.chars, None);
}

#[test]
fn only_matching_characters_are_compared_and_adjacent_spans_merge() {
    let a = body(&["甲乙丙丁，原字"]);
    let new = r#"<w:r><w:t>甲</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>乙</w:t></w:r><w:r><w:rPr><w:b w:val="1"/></w:rPr><w:t>丙</w:t></w:r><w:r><w:t>丁，新字</w:t></w:r>"#;
    let b = compare_doc(&compare_para("", new), &[]);
    let out = diff(&a, &b);
    assert_eq!(out.counts.changed, 1);
    let changes = &out.format[0].changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].chars, Some([1, 3]));
    assert_eq!(changes[0].quote.as_deref(), Some("乙丙"));
    assert_eq!(changes[0].after, "加粗");
}

#[test]
fn definition_changes_are_not_repeated_on_paragraphs() {
    let out = diff(&fixture("readback-original"), &fixture("readback-edited"));
    assert_eq!(out.styles.len(), 1);
    assert_eq!((&*out.styles[0].style, out.styles[0].used), ("标题 2", 1));
    let change = &out.styles[0].changes[0];
    assert_eq!((&*change.before, &*change.after), ("14 磅", "15 磅"));
    assert!(out.format.iter().all(|f| f.para != 2));
}

#[test]
fn inherited_change_and_explicit_override_have_separate_entries() {
    let a = fixture("readback-original");
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(r#"w:line="360""#, r#"w:line="300""#)
    });
    let b = change_part(&b, "word/document.xml", |s| {
        s.replacen(
            r#"<w:pStyle w:val="ReportBody"/>"#,
            r#"<w:pStyle w:val="ReportBody"/><w:spacing w:line="300"/>"#,
            1,
        )
    });
    let out = diff(&a, &b);
    assert_eq!(out.styles.len(), 1);
    assert_eq!(out.format.len(), 1);
    assert_eq!(out.format[0].para, 3);
    assert!(out.uniform.is_empty());
}

#[test]
fn theme_font_matches_its_explicit_typeface() {
    let a = body(&["字体按主题解析"]);
    let with_font = |p: &Package, attrs: &str| {
        change_part(p, "word/document.xml", |s| {
            s.replace("<w:r>", &format!("<w:r><w:rPr><w:rFonts {attrs}/></w:rPr>"))
        })
    };
    let mut b = with_font(
        &a,
        r#"w:asciiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia""#,
    );
    b.set("word/theme/theme1.xml", br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme><a:minorFont><a:latin typeface="Arial"/><a:ea typeface="Songti"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#.to_vec());
    let c = with_font(&a, r#"w:ascii="Arial" w:eastAsia="Songti""#);
    assert!(diff(&b, &c).same_content);
    let changed = diff(&a, &b);
    let fonts = &changed.format[0].changes;
    assert_eq!((&*fonts[0].after, &*fonts[1].after), ("Songti", "Arial"));
}

#[test]
fn page_settings_are_grouped_by_section() {
    let a = fixture("readback-original");
    let b = fixture("readback-edited");
    let out = diff(&a, &b);
    assert_eq!(out.page.len(), 1);
    let page = &out.page[0];
    assert_eq!(page.section, 1);
    let c = &page.changes[0];
    assert_eq!(
        (c.prop, &*c.before, &*c.after),
        ("margin_left", "3.17 厘米", "2.5 厘米")
    );
    let mut odd = a.clone();
    odd.set("word/settings.xml", br#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:evenAndOddHeaders/></w:settings>"#.to_vec());
    assert_eq!(diff(&a, &odd).page[0].changes[0].prop, "different_odd_even");
}

#[test]
fn uniform_requires_every_original_paragraph_of_the_style() {
    let a = fixture("readback-original");
    let b = fixture("readback-edited");
    let out = diff(&a, &b);
    assert_eq!(out.format.len(), 6);
    assert_eq!(out.uniform.len(), 1);
    let u = &out.uniform[0];
    assert_eq!(
        (&*u.style, u.prop, &*u.before, &*u.after),
        ("正文", "line_spacing", "1.5 倍", "1.25 倍")
    );
    assert_eq!(u.paras, (3..=8).collect::<Vec<_>>());
    let b = change_part(&b, "word/document.xml", |s| {
        s.replacen(r#"<w:spacing w:line="300" w:lineRule="auto"/>"#, "", 1)
    });
    assert!(diff(&a, &b).uniform.is_empty());
}

#[test]
fn comment_is_new_only_when_author_text_and_quote_do_not_match() {
    let a = fixture("readback-original");
    let b = fixture("readback-edited");
    let out = diff(&a, &b);
    let c = &out.comments[0];
    assert_eq!(
        (c.comment, &*c.author, c.para, c.new),
        (1, "Elen", Some(5), true)
    );
    assert_eq!(c.quote, "样本使用同一套口径，便于各组对照。另有补充说明。");
    assert_eq!(c.date.as_deref(), Some("2026-12-01T09:00:00Z"));
    let edited = change_part(&b, "word/document.xml", |s| {
        s.replace("参考资料", "原始资料")
    });
    assert!(!diff(&b, &edited).comments[0].new);
}

#[test]
fn accepted_revisions_are_listed_and_their_text_changes_keep_numbers() {
    let out = diff(&fixture("readback-original"), &fixture("readback-tracked"));
    assert_eq!(
        out.revisions
            .iter()
            .map(|r| (r.revision, r.para))
            .collect::<Vec<_>>(),
        [(1, 3), (2, 5), (3, 6)]
    );
    assert_eq!(out.text[0].revisions, [1]);
    assert_eq!(out.text[1].revisions, [2]);
    assert_eq!(out.counts.format, 1);
    assert_eq!(out.format[0].changes[0].chars, Some([0, 4]));
}

#[test]
fn merging_uses_first_source_number_and_later_paragraph_keeps_its_original_number() {
    let a = body(&[
        "第一段写得足够长，能够保持对齐。",
        "后面这段也有一处老文字。",
    ]);
    let p = |s| compare_para("", &compare_run(s));
    let b = compare_doc(
        &format!(
            "{}{}{}",
            compare_para(
                r#"<w:rPr><w:del w:id="1" w:author="导师"/></w:rPr>"#,
                &compare_run("第一段写得足够长，")
            ),
            p("能够保持对照。"),
            p("后面这段也有一处新文字。")
        ),
        &[],
    );
    let out = diff(&a, &b);
    assert_eq!(
        out.text
            .iter()
            .map(|t| (t.para, t.old_para))
            .collect::<Vec<_>>(),
        [(Some(1), Some(1)), (Some(3), Some(2))]
    );
    assert_eq!(out.text[0].revisions, [1]);
    assert_eq!(out.revisions[0].para, 1);
}

#[test]
fn additions_and_deletions_use_word_read_positions() {
    let a = body(&["一、共同开头", "删除甲乙丙丁", "二、共同结尾"]);
    let b = body(&["一、共同开头", "二、共同结尾", "新增戊己庚辛"]);
    let out = diff(&a, &b);
    assert_eq!(
        (out.text[0].kind, out.text[0].para, out.text[0].old_para),
        (Kind::Deleted, Some(2), Some(2))
    );
    assert_eq!(
        (out.text[1].kind, out.text[1].para, out.text[1].old_para),
        (Kind::Added, Some(3), None)
    );
}

#[test]
fn table_cell_reuses_physical_paragraph_and_cell_coordinates() {
    let a = compare_doc(&compare_table(&[&["同样的字", "这里填的是旧值"]]), &[]);
    let b = compare_doc(&compare_table(&[&["同样的字", "这里填的是新值"]]), &[]);
    let out = diff(&a, &b);
    assert_eq!(out.counts.changed, 1);
    assert_eq!(out.text[0].para, Some(2));
    assert_eq!(
        serde_json::to_value(&out.text[0].container).unwrap(),
        json!({"in": "table", "table": 1, "row": 1, "col": 2})
    );
}

#[test]
fn footnotes_and_headers_are_separate_stories() {
    let body = compare_para(
        "",
        r#"<w:r><w:t>正文不变</w:t><w:footnoteReference w:id="1"/></w:r>"#,
    );
    let mut a = compare_doc(&body, &["脚注中使用旧报告"]);
    for (ty, label) in [("header", "页眉"), ("footer", "页脚")] {
        a = change_part(&a, "word/document.xml", |s| {
            s.replace(
                "<w:sectPr>",
                &format!(r#"<w:sectPr><w:{ty}Reference w:type="default" r:id="{ty}"/>"#),
            )
        });
        a = change_part(&a, "word/_rels/document.xml.rels", |s| {
            s.replace("</Relationships>", &format!(r#"<Relationship Id="{ty}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{ty}1.xml"/></Relationships>"#))
        });
        let tag = if ty == "header" { "hdr" } else { "ftr" };
        a.set(&format!("word/{ty}1.xml"), format!(r#"<w:{tag} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>{label}中使用旧报告</w:t></w:r></w:p></w:{tag}>"#).into_bytes());
    }
    let mut b = a.clone();
    for part in ["word/footnotes.xml", "word/header1.xml", "word/footer1.xml"] {
        b = change_part(&b, part, |s| s.replace("旧报告", "新报告"));
    }
    let out = diff(&a, &b);
    assert_eq!(out.counts.changed, 3);
    let containers: Vec<Value> = out
        .text
        .iter()
        .map(|t| serde_json::to_value(&t.container).unwrap()["in"].clone())
        .collect();
    assert_eq!(
        containers,
        [json!("footnote"), json!("header"), json!("footer")]
    );
    assert!(out.text.iter().all(|t| t.para == Some(1)));
}

#[test]
fn formula_and_image_additions_are_listed_as_objects() {
    let a = body(&["原本这一段有一行内容。"]);
    let b = compare_doc(
        &compare_para(
            "",
            r#"<w:r><w:t>原本这一段有一行内容。</w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:drawing/></w:r>"#,
        ),
        &[],
    );
    let out = diff(&a, &b);
    assert_eq!(out.text.len(), 1);
    let note = out.text[0].note.as_deref().unwrap();
    assert!(note.contains("公式") && note.contains("图"), "{note}");
    assert_ne!(out.fingerprint.original, out.fingerprint.file);
}

#[test]
fn limit_caps_each_section_without_losing_counts() {
    let a = open(&fixture("readback-original"));
    let b = open(&fixture("readback-edited"));
    let out = readback::run(&a, &b, &Options { limit: 1 }, &Cancel::new()).unwrap();
    assert!(out.truncated);
    assert_eq!(
        (out.text.len(), out.counts.changed, out.counts.added),
        (1, 1, 1)
    );
    assert_eq!((out.format.len(), out.counts.format), (1, 6));
    assert_eq!(
        (
            out.styles.len(),
            out.page.len(),
            out.comments.len(),
            out.uniform.len()
        ),
        (1, 1, 1, 1)
    );
}

#[test]
fn dissimilar_documents_warn_and_still_report_additions_and_deletions() {
    let out = diff(&body(&["甲甲甲", "乙乙乙"]), &body(&["丙丙丙", "丁丁丁"]));
    assert_eq!(
        (out.counts.changed, out.counts.added, out.counts.deleted),
        (0, 2, 2)
    );
    assert!(
        out.warnings
            .iter()
            .any(|s| s.contains("多半不是同一份报告的副本"))
    );
}

#[test]
fn fingerprint_ignores_simulated_resave_properties_and_unused_style() {
    let a = fixture("readback-original");
    let saved = fixture("readback-resaved");
    let value = |p: &Package| {
        readback::fingerprint(&open(p), &Cancel::new())
            .unwrap()
            .value
    };
    let original = value(&a);
    assert!(original.starts_with("wfp3:") && original.len() == 69);
    assert_ne!(a.write().unwrap(), saved.write().unwrap());
    assert_eq!(original, value(&saved));
    let modified = change_part(&a, "docProps/core.xml", |s| s.replace("样本", "样本的作者"));
    assert_eq!(original, value(&modified));
    let unused = change_part(&a, "word/styles.xml", |s| {
        s.replace(r#"<w:sz w:val="22"/>"#, r#"<w:sz w:val="26"/>"#)
    });
    assert_eq!(original, value(&unused));
    assert!(diff(&a, &unused).styles.is_empty());
    let edited = change_part(&a, "word/document.xml", |s| {
        s.replace("资料核对报告", "资料核验报告")
    });
    assert_ne!(original, value(&edited));
}

#[test]
fn cancellation_is_returned_before_comparison() {
    let a = open(&fixture("readback-original"));
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(
        readback::run(&a, &a, &Options::default(), &cancel),
        Err(Error::Cancelled)
    ));
}

fn notes_doc(notes: &[&str]) -> Package {
    let body: String = (0..notes.len())
        .map(|i| {
            compare_para(
                "",
                &format!(
                    r#"{}<w:r><w:footnoteReference w:id="{}"/></w:r>"#,
                    compare_run(&format!("正文第{}段，足够长的一段话。", i + 1)),
                    i + 1
                ),
            )
        })
        .collect();
    compare_doc(&body, notes)
}

#[test]
fn footnotes_follow_reference_order_not_xml_ids() {
    let a = notes_doc(&["脚注甲：来源一。", "脚注乙：来源二。"]);
    let renumbered = ["word/document.xml", "word/footnotes.xml"]
        .into_iter()
        .fold(a.clone(), |p, part| {
            change_part(&p, part, |s| {
                s.replace(r#"w:id="2""#, r#"w:id="9""#)
                    .replace(r#"w:id="1""#, r#"w:id="7""#)
            })
        });
    let out = diff(&a, &renumbered);
    assert!(out.same_content, "{:?}", out.text);
    let b = notes_doc(&[
        "新加的脚注：来源零。",
        "脚注甲：来源一。",
        "脚注乙：来源二。",
    ]);
    let out = diff(&a, &b);
    let notes: Vec<_> = out
        .text
        .iter()
        .filter(|t| serde_json::to_value(&t.container).unwrap()["in"] == "footnote")
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].kind, Kind::Added);
    assert!(notes[0].after.contains("新加的脚注"));
    assert_eq!(notes[0].label, "脚注 1");
}

#[test]
fn switching_paragraph_style_is_not_swallowed_by_a_default_change() {
    let a = fixture("readback-original");
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(
            r#"<w:sz w:val="24"/></w:rPr></w:rPrDefault>"#,
            r#"<w:sz w:val="26"/></w:rPr></w:rPrDefault>"#,
        )
    });
    let b = change_part(&b, "word/document.xml", |s| {
        s.replacen(
            r#"<w:pStyle w:val="ReportBody"/>"#,
            r#"<w:pStyle w:val="Heading2"/>"#,
            1,
        )
    });
    let out = diff(&a, &b);
    let para = out.format.iter().find(|f| f.para == 3).unwrap();
    let size = para.changes.iter().find(|c| c.prop == "size").unwrap();
    assert_eq!((&*size.before, &*size.after), ("12 磅", "14 磅"));
    assert!(para.changes.iter().any(|c| c.prop == "style"));
    // 别的「正文」段跟着文档默认变的仍算样式带来的
    assert!(out.format.iter().all(|f| f.para == 3), "{:?}", out.format);
}

const TOGGLE_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="H1"><w:name w:val="H1"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="H2"><w:name w:val="H2"/><w:basedOn w:val="H1"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style></w:styles>"#;

fn toggle_doc(style: &str, rpr: &str) -> Package {
    let run = format!("<w:r><w:rPr>{rpr}</w:rPr><w:t>标题二的文字</w:t></w:r>");
    let pkg = compare_doc(
        &compare_para(&format!(r#"<w:pStyle w:val="{style}"/>"#), &run),
        &[],
    );
    change_part(&pkg, "word/styles.xml", |_| TOGGLE_STYLES.into())
}

#[test]
fn toggles_override_within_a_chain_and_flip_between_style_kinds() {
    // H2 基于 H1，两个都写加粗：同一条链里子样式覆盖父样式，仍是加粗
    let out = diff(&toggle_doc("H2", ""), &toggle_doc("H2", "<w:b/>"));
    assert!(
        out.same_content && out.format.is_empty(),
        "{:?}",
        out.format
    );
    // 段落样式加粗、字符样式也加粗：两层之间取反，不加粗
    let strong = toggle_doc("H1", r#"<w:rStyle w:val="Strong"/>"#);
    let off = toggle_doc("H1", r#"<w:rStyle w:val="Strong"/><w:b w:val="0"/>"#);
    assert!(diff(&strong, &off).same_content);
    let on = toggle_doc("H1", r#"<w:rStyle w:val="Strong"/><w:b/>"#);
    let change = &diff(&strong, &on).format[0].changes[0];
    assert_eq!((change.prop, &*change.after), ("bold", "加粗"));
}

#[test]
fn many_consecutive_edits_still_pair_paragraphs() {
    let paras = |word: &str, extra: Option<usize>| {
        let mut v: Vec<String> = (0..250)
            .map(|i| format!("第{i}段讨论{word}的来源与口径。"))
            .collect();
        if let Some(at) = extra {
            v.insert(at, "插进来的一段全新的话，和别的段落都不一样。".into());
        }
        let v: Vec<&str> = v.iter().map(String::as_str).collect();
        body(&v)
    };
    let a = paras("数据", None);
    let out = diff(&a, &paras("资料", None));
    assert_eq!(
        (out.counts.changed, out.counts.added, out.counts.deleted),
        (250, 0, 0)
    );
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let out = diff(&a, &paras("资料", Some(100)));
    assert_eq!(
        (out.counts.changed, out.counts.added, out.counts.deleted),
        (250, 1, 0)
    );
    let added = out.text.iter().find(|t| t.kind == Kind::Added).unwrap();
    assert_eq!(added.para, Some(101));
}

#[test]
fn deleted_paragraph_mark_does_not_lend_its_number_to_the_next_paragraph() {
    let p = |s| compare_para("", &compare_run(s));
    let a = compare_doc(
        &[
            p("第一段内容足够长，便于对齐。"),
            p("第二段要被整段删除掉。"),
            p("第三段写的是结论部分。"),
        ]
        .concat(),
        &[],
    );
    let b = compare_doc(
        &[
            p("第一段内容足够长，便于对齐。"),
            compare_para(
                r#"<w:rPr><w:del w:id="1" w:author="导师" w:date="2026-12-01T00:00:00Z"/></w:rPr>"#,
                r#"<w:del w:id="2" w:author="导师" w:date="2026-12-01T00:00:00Z"><w:r><w:delText>第二段要被整段删除掉。</w:delText></w:r></w:del>"#,
            ),
            p("第三段写的是新结论部分。"),
        ]
        .concat(),
        &[],
    );
    let out = diff(&a, &b);
    let changed = out
        .text
        .iter()
        .find(|t| t.kind == Kind::Changed)
        .expect("第三段改了");
    assert_eq!((changed.para, changed.old_para), (Some(3), Some(3)));
    assert!(changed.label.contains('3'), "{}", changed.label);
    let deleted = out.text.iter().find(|t| t.kind == Kind::Deleted).unwrap();
    assert_eq!(deleted.old_para, Some(2));
}

const IMAGE_REL: &str = r#"<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>"#;
const LINK_REL: &str = r#"<Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a" TargetMode="External"/>"#;
const NUMBERING_REL: &str = r#"<Relationship Id="rIdNum" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#;

fn with_parts(body_xml: &str) -> Package {
    let mut pkg = compare_doc(body_xml, &[]);
    pkg = change_part(&pkg, "word/_rels/document.xml.rels", |s| {
        s.replace(
            "</Relationships>",
            &format!("{IMAGE_REL}{LINK_REL}{NUMBERING_REL}</Relationships>"),
        )
    });
    pkg.set("word/media/image1.png", b"first image bytes".to_vec());
    pkg.set("word/numbering.xml", br#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#.to_vec());
    pkg
}

fn rich_doc() -> Package {
    let picture = r#"<w:r><w:t>图在这里</w:t></w:r><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let link = r#"<w:r><w:t>见</w:t></w:r><w:hyperlink r:id="rIdLink"><w:r><w:t>这个网页</w:t></w:r></w:hyperlink>"#;
    let field = r#"<w:r><w:t>第 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF _Ref1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t> 节</w:t></w:r>"#;
    with_parts(
        &[
            compare_para("", picture),
            compare_para(
                r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
                &compare_run("列表里的一项"),
            ),
            compare_para("", &compare_run("这段字会被隐藏")),
            compare_para("", link),
            compare_para("", field),
        ]
        .concat(),
    )
}

#[test]
fn image_list_hidden_link_and_field_changes_are_not_same_content() {
    let a = rich_doc();
    assert!(diff(&a, &a.clone()).same_content);

    let mut swapped = a.clone();
    swapped.set("word/media/image1.png", b"second image bytes".to_vec());
    let out = diff(&a, &swapped);
    assert!(!out.same_content);
    assert_eq!(out.text.len(), 1);
    assert_eq!(
        (out.text[0].kind, out.text[0].note.as_deref()),
        (Kind::Changed, Some("换了图片"))
    );

    let level = change_part(&a, "word/document.xml", |s| {
        s.replace(r#"<w:ilvl w:val="0"/>"#, r#"<w:ilvl w:val="1"/>"#)
    });
    let out = diff(&a, &level);
    let change = &out.format[0].changes[0];
    assert_eq!(
        (change.prop, &*change.before, &*change.after),
        ("list", "编号 1 级", "项目符号 2 级")
    );
    let unlisted = change_part(&a, "word/document.xml", |s| {
        s.replace(
            r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
            "",
        )
    });
    assert_eq!(diff(&a, &unlisted).format[0].changes[0].after, "无");

    let hidden = change_part(&a, "word/document.xml", |s| {
        s.replace(
            r#"<w:r><w:t xml:space="preserve">这段字会被隐藏"#,
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t xml:space="preserve">这段字会被隐藏"#,
        )
    });
    let out = diff(&a, &hidden);
    let change = &out.format[0].changes[0];
    assert_eq!(
        (change.prop, &*change.before, &*change.after),
        ("hidden", "不隐藏", "隐藏")
    );

    let empty = |out: &Readback| {
        let c = &out.counts;
        !out.same_content
            && [
                c.changed,
                c.added,
                c.deleted,
                c.format,
                c.uniform,
                c.styles,
                c.page,
                c.comments,
                c.revisions,
            ]
            .iter()
            .all(|n| *n == 0)
    };
    let link = change_part(&a, "word/_rels/document.xml.rels", |s| {
        s.replace("https://example.com/a", "https://example.com/b")
    });
    assert!(empty(&diff(&a, &link)));
    let field = change_part(&a, "word/document.xml", |s| s.replace("_Ref1", "_Ref2"));
    assert!(empty(&diff(&a, &field)));
    let spaced = change_part(&a, "word/document.xml", |s| {
        s.replace(r#" REF _Ref1 \h "#, r#"  REF   _Ref1 \h"#)
    });
    assert!(diff(&a, &spaced).same_content);
}

#[test]
fn fingerprint_change_without_listed_changes_is_explained() {
    let a = rich_doc();
    let link = change_part(&a, "word/_rels/document.xml.rels", |s| {
        s.replace("https://example.com/a", "https://example.com/b")
    });
    let dir = std::env::temp_dir().join(format!("engine-word-readback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (original, file) = (dir.join("original.docx"), dir.join("file.docx"));
    std::fs::write(&original, a.write().unwrap()).unwrap();
    std::fs::write(&file, link.write().unwrap()).unwrap();
    let host = engine_core::call::LocalHost { yes: false };
    let cancel = Cancel::new();
    let out = engine_word::tools::call(
        "word_readback",
        &json!({ "file": file, "original": original }),
        &host.ctx(&cancel),
    )
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.data["same_content"], json!(false));
    assert!(
        out.text.starts_with(
            "读回好了：内容指纹变了，但列得出的改动里没有（可能改了超链接地址或域代码），请站主说一下改了什么。"
        ),
        "{}",
        out.text
    );
}

#[test]
fn failed_in_memory_accept_falls_back_to_tracked_comparison() {
    readback::fail_accept(true);
    let result = readback::run(
        &open(&fixture("readback-original")),
        &open(&fixture("readback-tracked")),
        &Options::default(),
        &Cancel::new(),
    );
    readback::fail_accept(false);
    let out = result.unwrap();
    assert!(!out.same_content);
    assert_eq!(out.revisions.len(), 3);
    assert!(
        out.warnings
            .iter()
            .any(|w| w == "修订没能在内存里接受，按带修订的原样比的。"),
        "{:?}",
        out.warnings
    );
}

// ---------- 第二轮：Word（Mac 中文版）原样另存只改写法，不算改动 ----------

fn with_styles(body_xml: &str, styles: &str) -> Package {
    let pkg = compare_doc(body_xml, &[]);
    change_part(&pkg, "word/styles.xml", |_| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles}</w:styles>"#
        )
    })
}

#[test]
fn chinese_font_names_written_in_english_are_the_same_font() {
    let a = fixture("readback-original");
    let font = |p: &Package, run: &str| {
        change_part(p, "word/document.xml", |s| {
            let at = s.find("报告从三个角度").unwrap();
            let r = s[..at].rfind("<w:r>").unwrap() + "<w:r>".len();
            let mut s = s.clone();
            s.insert_str(r, &format!("<w:rPr><w:rFonts {run}/></w:rPr>"));
            s
        })
    };
    let a = font(
        &a,
        r#"w:ascii="楷体_GB2312" w:hAnsi="楷体_GB2312" w:eastAsia="华文中宋""#,
    );
    // Word 另存：中文字体名写成英文
    let saved = change_part(&a, "word/styles.xml", |s| s.replace("宋体", "SimSun"));
    let saved = change_part(&saved, "word/document.xml", |s| {
        s.replace("楷体_GB2312", "KaiTi_GB2312")
            .replace("华文中宋", "STZhongsong")
    });
    let out = diff(&a, &saved);
    assert!(out.same_content, "{:?} {:?}", out.format, out.styles);
    assert_eq!(
        readback::fingerprint(&open(&a), &Cancel::new()).unwrap(),
        readback::fingerprint(&open(&saved), &Cancel::new()).unwrap()
    );
    // 真换了字体，值写中文名
    let changed = change_part(&saved, "word/document.xml", |s| {
        s.replace("STZhongsong", "STXingkai")
    });
    let c = &diff(&a, &changed).format[0].changes[0];
    assert_eq!(
        (c.prop, &*c.before, &*c.after, &*c.raw.after),
        (
            "font_east_asia",
            "华文中宋",
            "华文行楷",
            "eastAsia=STXingkai"
        )
    );
}

#[test]
fn indents_written_in_characters_ignore_recomputed_twips() {
    let styles = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:ind w:firstLineChars="200" w:firstLine="200"/></w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:style>"#;
    let doc = |first: &str, left: &str| {
        with_styles(
            &[
                compare_para(
                    &format!(r#"<w:ind w:firstLine="{first}"/>"#),
                    &compare_run("首行按字符缩进的一段。"),
                ),
                compare_para(
                    &format!(r#"<w:ind w:leftChars="400" w:left="{left}"/>"#),
                    &compare_run("左边按字符缩进的一段。"),
                ),
            ]
            .concat(),
            styles,
        )
    };
    let a = doc("482", "3611");
    // Word 另存照字符数重算 twips：482 → 489、3611 → 3667
    let saved = doc("489", "3667");
    let out = diff(&a, &saved);
    assert!(out.same_content, "{:?}", out.format);
    let wider = change_part(&saved, "word/document.xml", |s| {
        s.replace(r#"w:leftChars="400""#, r#"w:leftChars="600""#)
    });
    let c = &diff(&a, &wider).format[0].changes[0];
    assert_eq!(
        (c.prop, &*c.before, &*c.after),
        ("indent_left", "4 字符", "6 字符")
    );
}

/// WPS 写的样式：id 是 a、a0、a1……，内置样式用中文名
const WPS_STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsia="宋体"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="普通"/><w:pPr><w:jc w:val="both"/></w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="character" w:default="1" w:styleId="a0"><w:name w:val="默认段落字体"/></w:style><w:style w:type="paragraph" w:styleId="a1"><w:name w:val="段落"/><w:basedOn w:val="a"/><w:pPr><w:jc w:val="both"/><w:ind w:firstLineChars="200"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="a2"><w:name w:val="参考"/><w:basedOn w:val="a"/><w:rPr><w:sz w:val="21"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="a3"><w:name w:val="备用"/><w:rPr><w:sz w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="标题 1"/><w:basedOn w:val="a"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>"#;

/// Word 另存以后：内置样式换成英文 id 和名字，a 开头的 id 重新分给别的样式，字号挪进文档默认，「段落」不再自己写对齐，
/// 没人用的「备用」被改了
fn word_styles(reference_size: u32) -> String {
    format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsia="SimSun"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:jc w:val="both"/></w:pPr></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style><w:style w:type="paragraph" w:styleId="a"><w:name w:val="段落"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:firstLineChars="200"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="a0"><w:name w:val="参考"/><w:basedOn w:val="Normal"/><w:rPr><w:sz w:val="{reference_size}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="a1"><w:name w:val="备用"/><w:rPr><w:sz w:val="40"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>"#
    )
}

fn styled_doc(ids: [&str; 4], styles: &str) -> Package {
    let [heading, body, reference, plain] = ids;
    let p = |id: &str, text: &str| {
        let ppr = if id.is_empty() {
            String::new()
        } else {
            format!(r#"<w:pStyle w:val="{id}"/>"#)
        };
        compare_para(&ppr, &compare_run(text))
    };
    with_styles(
        &[
            p(heading, "第一章 绪论"),
            p(body, "正文用的是「段落」样式，首行缩进两个字。"),
            p(body, "第二段正文也用「段落」样式。"),
            p(reference, "参考文献的一条。"),
            p(plain, "没有写样式的一段，用默认的普通样式。"),
        ]
        .concat(),
        styles,
    )
}

#[test]
fn styles_renamed_by_word_match_by_name_and_compare_effective_values() {
    let a = styled_doc(["1", "a1", "a2", ""], WPS_STYLES);
    let saved = styled_doc(["Heading1", "a", "a0", ""], &word_styles(21));
    let out = diff(&a, &saved);
    assert!(
        out.same_content && out.styles.is_empty(),
        "{:?} {:?}",
        out.styles,
        out.format
    );
    // 真改了用到的样式：只列这一个，段上不重复列；没人用的「备用」不列
    let edited = styled_doc(["Heading1", "a", "a0", ""], &word_styles(18));
    let out = diff(&a, &edited);
    assert_eq!(out.styles.len(), 1, "{:?}", out.styles);
    let s = &out.styles[0];
    assert_eq!((&*s.style, &*s.id, s.used), ("参考", "a0", 1));
    assert_eq!(
        s.changes
            .iter()
            .map(|c| (c.prop, &*c.before, &*c.after))
            .collect::<Vec<_>>(),
        [("size", "10.5 磅", "9 磅")]
    );
    assert!(out.format.is_empty(), "{:?}", out.format);
}

#[test]
fn styles_without_matching_names_pair_by_the_paragraphs_that_use_them() {
    // 名字也被改了的样式，靠对齐上的段用的样式配对
    let a = styled_doc(["1", "a1", "a2", ""], WPS_STYLES);
    let saved = styled_doc(
        ["Heading1", "a", "a0", ""],
        &word_styles(21).replace("段落", "Body Para"),
    );
    let out = diff(&a, &saved);
    assert_eq!(out.styles.len(), 1, "{:?}", out.styles);
    let s = &out.styles[0];
    assert_eq!((s.kind, &*s.id), (Kind::Changed, "a"));
    assert_eq!(
        s.changes.iter().map(|c| c.prop).collect::<Vec<_>>(),
        ["name"]
    );
    assert!(out.text.is_empty());
}

#[test]
fn sample_survives_a_word_like_resave() {
    let a = fixture("readback-original");
    let styles = a.get_str("word/styles.xml").unwrap();
    assert!(styles.contains("<w:pPrDefault>") && styles.contains(r#"w:styleId="a6""#));
    let saved = change_part(&a, "word/styles.xml", |s| {
        s.replace("宋体", "SimSun")
            .replace(r#"<w:name w:val="普通"/>"#, r#"<w:name w:val="Normal"/>"#)
            .replace("</w:styles>", r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style><w:style w:type="numbering" w:default="1" w:styleId="NoList"><w:name w:val="No List"/></w:style></w:styles>"#)
    });
    let out = diff(&a, &saved);
    assert!(
        out.same_content && out.styles.is_empty(),
        "{:?} {:?}",
        out.styles,
        out.format
    );
}

#[test]
fn image_digest_ignores_relationship_ids_and_part_names() {
    let a = rich_doc();
    let mut renamed = change_part(&a, "word/_rels/document.xml.rels", |s| {
        s.replace("rIdImg", "rId42")
            .replace("media/image1.png", "media/image9.png")
    });
    renamed = change_part(&renamed, "word/document.xml", |s| {
        s.replace("rIdImg", "rId42")
    });
    let bytes = renamed.get("word/media/image1.png").unwrap().to_vec();
    renamed.set("word/media/image9.png", bytes);
    assert!(diff(&a, &renamed).same_content);
}

#[test]
fn svg_picture_ignores_its_redrawn_png_preview() {
    // 实测 Word 另存会重画 SVG 图外面那层 PNG 预览，SVG 字节不变
    let picture = r#"<w:r><w:drawing><wp:inline><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdImg"><a:extLst><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rIdSvg"/></a:ext></a:extLst></a:blip></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let mut a = with_parts(&compare_para("", picture));
    a = change_part(&a, "word/_rels/document.xml.rels", |s| {
        s.replace(
            "</Relationships>",
            r#"<Relationship Id="rIdSvg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.svg"/></Relationships>"#,
        )
    });
    a.set("word/media/image2.svg", b"<svg/>".to_vec());
    let mut redrawn = a.clone();
    redrawn.set("word/media/image1.png", b"png drawn again".to_vec());
    assert!(diff(&a, &redrawn).same_content);
    let mut swapped = a.clone();
    swapped.set("word/media/image2.svg", b"<svg><rect/></svg>".to_vec());
    let out = diff(&a, &swapped);
    assert!(!out.same_content);
    assert_eq!(out.text[0].note.as_deref(), Some("换了图片"));
}

#[test]
fn hanging_in_characters_compares_left_indent_past_the_hanging() {
    // 实测 Word 照悬挂的字符数重算悬挂，左缩进跟着加一样多：643/643 → 653/653
    let doc = |left: &str, hanging: &str| {
        body_with(&format!(
            r#"<w:ind w:left="{left}" w:hangingChars="200" w:hanging="{hanging}"/>"#
        ))
    };
    let a = doc("643", "643");
    assert!(diff(&a, &doc("653", "653")).same_content);
    // 有悬挂字符数时 Word 不用 left 的 twips（实测），改了也看不出来
    assert!(diff(&a, &doc("900", "653")).same_content);
}

fn body_with(ppr: &str) -> Package {
    with_styles(
        &compare_para(ppr, &compare_run("目  录")),
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="24"/></w:rPr></w:style>"#,
    )
}

#[test]
fn hyperlink_field_rewritten_as_element_is_the_same_link() {
    // 实测 Word 另存把 HYPERLINK 域改写成 w:hyperlink 元素，丢掉 \t 开关
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/a" \t "_blank" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>这个网页</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let element = r#"<w:hyperlink r:id="rIdLink"><w:r><w:t>这个网页</w:t></w:r></w:hyperlink>"#;
    let a = with_parts(&compare_para("", field));
    let b = with_parts(&compare_para("", element));
    assert!(diff(&a, &b).same_content);
    let other = with_parts(&compare_para(
        "",
        &field.replace("example.com/a", "example.com/b"),
    ));
    assert!(!diff(&a, &other).same_content);
}

#[test]
fn audit_01_style_cycle_terminates() {
    let a = with_styles(
        &compare_para(r#"<w:pStyle w:val="A"/>"#, &compare_run("循环样式")),
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:styleId="A"><w:name w:val="A"/><w:basedOn w:val="B"/></w:style><w:style w:type="paragraph" w:styleId="B"><w:name w:val="B"/><w:basedOn w:val="A"/></w:style>"#,
    );
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(r#"w:val="20""#, r#"w:val="24""#)
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(diff(&a, &b)).ok());
    let out = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(
        out.styles
            .iter()
            .flat_map(|s| &s.changes)
            .any(|c| c.prop == "size")
    );
}

#[test]
fn audit_02_toggle_layers() {
    for (name, doc, off, bold) in engine_word::samples::readback::toggle_cases() {
        let out = diff(&doc, &off);
        assert_eq!(!out.same_content, bold, "{name}");
        if bold {
            assert!(
                out.format
                    .iter()
                    .flat_map(|f| &f.changes)
                    .any(|c| c.prop == "bold" && c.before == "加粗" && c.after == "不加粗"),
                "{name}"
            );
        }
    }
}

#[test]
fn audit_03_theme_colour_and_numbering_override() {
    let a = body(&["核对颜色"]);
    let color = |attrs: &str| {
        change_part(&a, "word/document.xml", |s| {
            s.replace("<w:r>", &format!("<w:r><w:rPr><w:color {attrs}/></w:rPr>"))
        })
    };
    let mut theme = color(r#"w:val="000000" w:themeColor="accent1" w:themeTint="80""#);
    theme.set("word/theme/theme1.xml", br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="Probe"><a:accent1><a:srgbClr val="0000FF"/></a:accent1><a:accent2><a:srgbClr val="FF0000"/></a:accent2></a:clrScheme></a:themeElements></a:theme>"#.to_vec());
    assert!(diff(&theme, &color(r#"w:val="7F7FFF""#)).same_content);
    let shade = change_part(&theme, "word/document.xml", |s| {
        s.replace("themeTint", "themeShade")
    });
    assert!(diff(&shade, &color(r#"w:val="000080""#)).same_content);
    let fallback = |name: &str| color(&format!(r#"w:val="123456" w:themeColor="{name}""#));
    assert!(!diff(&fallback("accent1"), &fallback("accent2")).same_content);

    let a = rich_doc();
    let b = change_part(&a, "word/numbering.xml", |s| {
        s.replace("</w:num>", r#"<w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/><w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:lvlOverride></w:num>"#)
    });
    let out = diff(&a, &b);
    let change = &out.format[0].changes[0];
    assert_eq!(change.prop, "list");
    assert!(
        change.after.contains("项目符号")
            && change.after.contains('5')
            && change.after.contains('•')
    );
}

#[test]
fn audit_07_effective_hanging_indent() {
    let doc = |h| {
        body_with(&format!(
            r#"<w:ind w:left="1440" w:hangingChars="100" w:hanging="{h}"/>"#
        ))
    };
    assert!(diff(&doc(200), &doc(240)).same_content);
    let cleared = body_with(r#"<w:ind w:left="1440" w:hangingChars="0" w:hanging="240"/>"#);
    let out = diff(&doc(240), &cleared);
    let changes: Vec<_> = out.format[0]
        .changes
        .iter()
        .map(|c| (c.prop, c.before.as_str(), c.after.as_str()))
        .collect();
    // 清掉悬挂字符数以后 left 的 twips 才起作用
    assert_eq!(
        changes,
        [
            ("indent_first", "悬挂 1 字符", "悬挂 0.42 厘米"),
            ("indent_left", "0 厘米", "2.54 厘米"),
        ]
    );
    let shifted = body_with(r#"<w:ind w:left="1540" w:hangingChars="100" w:hanging="300"/>"#);
    assert!(diff(&doc(200), &shifted).same_content);
}

#[test]
fn audit_09_opposite_toggle_change_is_not_attributed() {
    let a = toggle_doc("H1", r#"<w:rStyle w:val="Strong"/>"#);
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replacen("<w:b/>", r#"<w:b w:val="0"/>"#, 1)
    });
    let out = diff(&a, &b);
    assert!(
        out.styles
            .iter()
            .flat_map(|s| &s.changes)
            .any(|c| c.prop == "bold" && c.after == "不加粗")
    );
    assert!(
        out.format
            .iter()
            .flat_map(|f| &f.changes)
            .any(|c| c.prop == "bold" && c.after == "加粗")
    );
}

#[test]
fn audit_04_shared_headers_are_compared_per_inheriting_section() {
    let a = engine_word::samples::readback::section_headers();
    let b = change_part(&a, "word/document.xml", |s| {
        s.replace(
            r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdA"/><w:pgSz"#,
            "<w:sectPr><w:pgSz",
        )
    });
    let out = diff(&a, &b);
    assert!(!out.same_content);
    assert_eq!(out.text.len(), 1, "{:?}", out.text);
    assert_eq!(
        (&*out.text[0].before, &*out.text[0].after),
        ("页眉甲", "页眉乙")
    );
    assert!(out.text[0].label.contains("第 3 节"));
}

#[test]
fn audit_05_break_geometry_link_range_table_and_list_presentation() {
    let mk = |fragment: &str| with_parts(&compare_para("", fragment));
    let a = mk("<w:r><w:t>甲</w:t><w:br/><w:t>乙</w:t></w:r>");
    for kind in ["page", "column"] {
        let b = change_part(&a, "word/document.xml", |s| {
            s.replace("<w:br/>", &format!(r#"<w:br w:type="{kind}"/>"#))
        });
        let out = diff(&a, &b);
        assert!(!out.same_content && out.text[0].note.as_deref().unwrap().contains("断行"));
    }
    let picture = rich_doc();
    let a = change_part(&picture, "word/document.xml", |s| {
        s.replace(
            "<wp:inline>",
            r#"<wp:inline><wp:extent cx="914400" cy="914400"/>"#,
        )
        .replace("</pic:blipFill>", r#"<a:srcRect l="0"/></pic:blipFill>"#)
    });
    for (before, after) in [
        (r#"cx="914400""#, r#"cx="1828800""#),
        (r#"l="0""#, r#"l="10000""#),
    ] {
        let b = change_part(&a, "word/document.xml", |s| s.replace(before, after));
        let out = diff(&a, &b);
        assert!(!out.same_content && out.text[0].note.as_deref().unwrap().contains("图片"));
    }
    let saved = change_part(&a, "word/document.xml", |s| {
        s.replace(r#"cx="914400""#, r#"cx="914401""#)
    });
    assert!(diff(&a, &saved).same_content);
    let linked = r#"<w:hyperlink r:id="rIdLink"><w:r><w:t>详情</w:t></w:r></w:hyperlink>"#;
    let plain = compare_run("详情");
    let out = diff(
        &mk(&format!("{linked}{plain}")),
        &mk(&format!("{plain}{linked}")),
    );
    assert!(!out.same_content && out.text[0].note.as_deref().unwrap().contains("超链接"));

    let table = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid><w:tr><w:tc><w:tcPr/><w:p><w:r><w:t>第一格</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let a = compare_doc(table, &[]);
    for changed in [
        table.replacen(r#"w:w="1000""#, r#"w:w="1200""#, 1),
        table.replace("<w:tcPr/>", r#"<w:tcPr><w:gridSpan w:val="2"/></w:tcPr>"#),
        table.replace(
            "<w:tcPr/>",
            r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>"#,
        ),
    ] {
        let out = diff(&a, &compare_doc(&changed, &[]));
        assert!(!out.same_content && !out.format.is_empty());
    }
    let a = rich_doc();
    for extra in [r#"<w:start w:val="4"/>"#, r#"<w:lvlText w:val="(%1)"/>"#] {
        let b = change_part(&a, "word/numbering.xml", |s| {
            s.replace(
                r#"<w:numFmt w:val="decimal"/>"#,
                &format!(r#"<w:numFmt w:val="decimal"/>{extra}"#),
            )
        });
        let out = diff(&a, &b);
        assert!(!out.same_content && out.format[0].changes.iter().any(|c| c.prop == "list"));
    }
}

#[test]
fn audit_06_large_alignment_keeps_anchors_and_compares_nearby_scores() {
    let make = |new| {
        engine_word::samples::readback::budget_changes(
            if new { "新" } else { "旧" },
            3000,
            new,
            true,
        )
    };
    let out = readback::run(
        &open(&make(false)),
        &open(&make(true)),
        &Options { limit: 3000 },
        &Cancel::new(),
    )
    .unwrap();
    assert_eq!(
        (out.counts.changed, out.counts.added, out.counts.deleted),
        (3000, 1, 0)
    );
    let inserted = out.text.iter().find(|t| t.kind == Kind::Added).unwrap();
    assert_eq!(inserted.para, Some(102));
    assert!(
        out.text
            .iter()
            .filter(|t| t.kind == Kind::Changed)
            .all(|t| t.spans.len() == 1 && t.spans[0].before == "旧")
    );
    let a = vec!["重复项预算为旧值"; 205];
    let b = vec!["重复项预算为新值"; 206];
    assert!(
        diff(&body(&a), &body(&b))
            .warnings
            .iter()
            .any(|w| w.contains("对齐不可靠"))
    );
}

#[test]
fn audit_10_character_diff_limit_keeps_exact_edges() {
    let (head, tail) = ("前".repeat(2000), "后".repeat(2000));
    let a = body(&[&format!("{head}{}{tail}", "甲".repeat(3000))]);
    let b = compare_doc(
        &compare_para(
            "",
            &format!(
                "<w:r><w:rPr><w:b/></w:rPr><w:t>前前</w:t></w:r>{}<w:r><w:rPr><w:b/></w:rPr><w:t>后后</w:t></w:r>",
                compare_run(&format!(
                    "{}{}{}",
                    "前".repeat(1998),
                    "乙".repeat(3000),
                    "后".repeat(1998)
                )),
            ),
        ),
        &[],
    );
    let out = diff(&a, &b);
    let ranges: Vec<_> = out
        .format
        .iter()
        .flat_map(|f| &f.changes)
        .filter(|c| c.prop == "bold")
        .map(|c| c.chars)
        .collect();
    assert_eq!(ranges, [Some([0, 2]), Some([6998, 7000])]);
}

fn audit_tool(
    a: &Package,
    b: &Package,
    extra: Value,
) -> Result<engine_core::call::Output, engine_core::call::ToolError> {
    use engine_core::call::{Files, LocalHost, ToolError};
    struct Inputs([Vec<u8>; 2]);
    impl Files for Inputs {
        fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
            Ok(self.0[usize::from(path.ends_with("/file.docx"))].clone())
        }
    }
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let inputs = Inputs([a.write().unwrap(), b.write().unwrap()]);
    let mut ctx = host.ctx(&cancel);
    ctx.files = &inputs;
    let mut args =
        json!({"original": "/private/input/original.docx", "file": "/private/input/file.docx"});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    engine_word::tools::call("word_readback", &args, &ctx)
}

#[test]
fn audit_08_format_ranges_use_each_original_paragraph() {
    let a = body(&["甲乙丙丁"]);
    let merge = r#"<w:rPr><w:del w:id="1" w:author="审核"/></w:rPr>"#;
    let bold = |s: &str| format!("<w:r><w:rPr><w:b/></w:rPr><w:t>{s}</w:t></w:r>");
    let b = compare_doc(
        &[
            compare_para(merge, &format!("{}{}", compare_run("甲"), bold("乙"))),
            compare_para("", &format!("{}{}", bold("丙"), compare_run("丁"))),
        ]
        .concat(),
        &[],
    );
    let out = diff(&a, &b);
    let ranges: Vec<_> = out
        .format
        .iter()
        .flat_map(|f| {
            f.changes
                .iter()
                .map(move |c| (f.para, c.chars, c.quote.as_deref()))
        })
        .collect();
    assert_eq!(
        ranges,
        [(1, Some([1, 2]), Some("乙")), (2, Some([0, 1]), Some("丙"))]
    );

    readback::fail_accept(true);
    let result = audit_tool(&a, &b, json!({}));
    readback::fail_accept(false);
    let out = result.unwrap();
    assert!(out.text.contains("按带修订的原样比"));
    assert!(!out.text.contains("按全部接受以后的样子比的"));

    let input = engine_word::samples::readback::partly_accepted();
    let out = audit_tool(&body(&["开头", "末段"]), &input, json!({})).unwrap();
    assert_eq!(out.data["revision_view"], "partial");
    assert!(out.text.contains("只接受了其中一部分修订"));
    assert!(
        out.data["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("未能在内存接受"))
    );
}

#[test]
fn audit_11_moving_comment_to_identical_text_changes_anchor() {
    let make = engine_word::samples::readback::comment_anchor;
    let out = audit_tool(&make(false), &make(true), json!({})).unwrap();
    assert_eq!(out.data["same_content"], false);
    let c = &out.data["comments"][0];
    assert_eq!(c["new"], false);
    assert_eq!(c["previous_anchor"]["start"]["para"], 1);
    assert_eq!(c["anchor"]["start"]["para"], 2);
    assert_eq!(c["anchor"]["end"]["char"], 3);
    assert!(out.text.contains("位置变了"));
}

#[test]
fn audit_13_continuation_reaches_past_maximum_page_size() {
    let doc = |word| engine_word::samples::readback::budget_changes(word, 3001, false, false);
    let (a, b) = (doc("旧"), doc("新"));
    let mut args = json!({"limit": 3000});
    let mut seen = 0;
    loop {
        let out = audit_tool(&a, &b, args.clone()).unwrap();
        assert_eq!(out.data["counts"]["changed"], 3001);
        for row in out.data["text"].as_array().unwrap() {
            seen += 1;
            assert_eq!(row["para"], seen);
        }
        if !out.data["truncated"].as_bool().unwrap() {
            break;
        }
        let cursor = &out.data["next"][0];
        assert_eq!(out.next, Some(json!({"after":cursor})));
        assert_eq!(cursor["section"], "text");
        assert_eq!(cursor["offset"], seen);
        args["after"] = cursor.clone();
    }
    assert_eq!(seen, 3001);
}

fn assert_readback_pages(a: &Package, b: &Package, limit: usize) -> engine_core::call::Output {
    let expected = serde_json::to_value(
        readback::run(&open(a), &open(b), &Options { limit: 3000 }, &Cancel::new()).unwrap(),
    )
    .unwrap();
    assert_eq!(expected["truncated"], false);
    let sections = [
        ("text", "文字"),
        ("format", "格式"),
        ("uniform", "全文统一候选"),
        ("styles", "样式"),
        ("page", "页面"),
        ("comments", "批注"),
        ("revisions", "修订"),
    ];
    let mut seen = [0; 7];
    let first = audit_tool(a, b, json!({"limit": limit})).unwrap();
    let mut pending = vec![None];
    while let Some(after) = pending.pop() {
        let out = match &after {
            None => audit_tool(a, b, json!({"limit": limit})).unwrap(),
            Some(cursor) => audit_tool(a, b, json!({"limit": limit, "after": cursor})).unwrap(),
        };
        assert_eq!(out.data["counts"], expected["counts"]);
        let next = out.data["next"].as_array().unwrap();
        assert_eq!(out.data["truncated"], !next.is_empty());
        let mut listed = 0;
        for (i, (section, title)) in sections.iter().enumerate() {
            let rows = out.data[section].as_array().unwrap();
            assert!(rows.len() <= limit);
            if after
                .as_ref()
                .is_some_and(|p: &Value| p["section"] != *section)
            {
                assert!(rows.is_empty());
                continue;
            }
            let all = expected[section].as_array().unwrap();
            let start = seen[i];
            let end = start + rows.len();
            assert_eq!(rows, &all[start..end]);
            seen[i] = end;
            listed += rows.len();
            if !rows.is_empty() {
                assert!(out.text.contains(&format!(
                    "### {title}（共 {} 条，本次第 {} 到第 {end} 条）",
                    all.len(),
                    start + 1
                )));
                let section_text = out
                    .text
                    .split_once(&format!("### {title}（"))
                    .unwrap()
                    .1
                    .split("\n### ")
                    .next()
                    .unwrap();
                for (row, line) in rows.iter().zip(section_text.split("\n- ").skip(1)) {
                    let check = |value: &Value| {
                        if let Some(s) = value.as_str() {
                            assert!(line.contains(s), "{section}: 未列出 {s}");
                        }
                    };
                    match *section {
                        "text" if row["kind"] == "changed" => {
                            for span in row["spans"].as_array().unwrap() {
                                check(&span["before"]);
                                check(&span["after"]);
                            }
                        }
                        "text" | "uniform" => {
                            check(&row["before"]);
                            check(&row["after"]);
                        }
                        "comments" | "revisions" => check(&row["text"]),
                        _ => {
                            for change in row["changes"].as_array().unwrap() {
                                check(&change["before"]);
                                check(&change["after"]);
                            }
                        }
                    }
                }
            }
            if end < all.len() {
                let cursor = next.iter().find(|p| p["section"] == *section).unwrap();
                assert_eq!(cursor["offset"], end);
                assert_eq!(cursor["files"].as_str().unwrap().len(), 16);
                assert!(out.text.contains(&cursor.to_string()));
                assert!(end > start);
                pending.push(Some(cursor.clone()));
            } else {
                assert!(!next.iter().any(|p| p["section"] == *section));
            }
        }
        assert_eq!(out.text.matches("\n- ").count(), listed);
    }
    for (i, (section, _)) in sections.iter().enumerate() {
        assert_eq!(seen[i], expected[section].as_array().unwrap().len());
    }
    first
}

#[test]
fn readback_pages_match_data_for_21_and_301_rows() {
    for count in [21, 301] {
        let make = |word| engine_word::samples::readback::budget_changes(word, count, false, false);
        let first = assert_readback_pages(&make("旧"), &make("新"), 300);
        assert_eq!(first.data["text"].as_array().unwrap().len(), count.min(300));
        assert_eq!(first.data["truncated"], count > 300);
    }
}

#[test]
fn readback_pages_show_both_ends_and_merge_nearby_spans() {
    let middle = "中间的原文不变。".repeat(30);
    let a = body(&[&format!("原头甲乙丙旧{middle}原尾")]);
    let b = body(&[&format!("新头甲乙丙改{middle}新尾")]);
    let out = assert_readback_pages(&a, &b, 300);
    assert_eq!(out.data["text"][0]["spans"].as_array().unwrap().len(), 3);
    assert_eq!(out.text.matches("→").count(), 2);
    assert!(out.text.contains("原头甲乙丙旧"));
    assert!(out.text.contains("新头甲乙丙改"));
}

#[test]
fn readback_pages_reserve_each_section_and_show_oversized_rows() {
    let a = body(&["保留段"]);
    let long = "新增长段".repeat(6000);
    let b = body(&["保留段", &long, "下一段"]);
    let out = assert_readback_pages(&a, &b, 300);
    assert_eq!(out.data["text"].as_array().unwrap().len(), 1);
    assert!(out.text.contains(&long));
    let b = body(&["保留段", "前面的新增段", &long]);
    let out = assert_readback_pages(&a, &b, 300);
    assert_eq!(out.data["text"].as_array().unwrap().len(), 1);
    assert_readback_pages(&b, &a, 300);

    let mut old = String::new();
    let mut new = String::new();
    let mut comments = String::new();
    for i in 0..40 {
        let original = format!("第{i}段保留的文字");
        old.push_str(&compare_para("", &compare_run(&original)));
        let revision = format!("第{i}处修订{}", "修订正文".repeat(200));
        new.push_str(&compare_para("", &format!(
            r#"<w:commentRangeStart w:id="{i}"/><w:r><w:rPr><w:b/></w:rPr><w:t>{original}</w:t></w:r><w:commentRangeEnd w:id="{i}"/><w:r><w:commentReference w:id="{i}"/></w:r><w:ins w:id="{i}" w:author="审核">{}</w:ins>"#, compare_run(&revision)
        )));
        let comment = format!("第{i}条批注{}", "批注正文".repeat(200));
        comments.push_str(&format!(
            r#"<w:comment w:id="{i}" w:author="审核">{}</w:comment>"#,
            compare_para("", &compare_run(&comment))
        ));
    }
    let a = compare_doc(&old, &[]);
    let mut b = compare_doc(&new, &[]);
    b.set("word/comments.xml", format!(r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{comments}</w:comments>"#).into_bytes());
    let out = assert_readback_pages(&a, &b, 300);
    for section in ["text", "comments", "revisions"] {
        assert!(!out.data[section].as_array().unwrap().is_empty());
        assert!(
            out.data["next"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["section"] == section)
        );
    }
    let b = change_part(&b, "word/comments.xml", |s| {
        s.replace("第0条批注", &"长批注".repeat(8000))
    });
    let out = assert_readback_pages(&a, &b, 300);
    assert_eq!(out.data["comments"].as_array().unwrap().len(), 1);
    assert!(out.text.contains(&"长批注".repeat(8000)));
}

#[test]
fn readback_cursor_binds_both_files_and_rejects_bad_offsets() {
    let a = fixture("readback-original");
    let b = fixture("readback-edited");
    let first = assert_readback_pages(&a, &b, 1);
    let cursor = &first.data["next"][0];
    let sha = &first.data["fingerprint"];
    let binding = common::hex(
        format!(
            "{}{}",
            sha["original_sha256"].as_str().unwrap(),
            sha["file_sha256"].as_str().unwrap()
        )
        .as_bytes(),
    );
    assert_eq!(cursor["files"], &binding[..16]);
    let continued = audit_tool(&a, &b, json!({"after": cursor})).unwrap();
    let legacy = audit_tool(
        &a,
        &b,
        json!({"after": {"section": cursor["section"], "offset": cursor["offset"]}}),
    )
    .unwrap();
    assert_eq!(continued.data, legacy.data);
    let changed = |p: &Package| {
        change_part(p, "word/document.xml", |s| {
            s.replace("</w:body>", "</w:body>\n")
        })
    };
    for (a, b) in [(&changed(&a), &b), (&a, &changed(&b))] {
        let error = audit_tool(a, b, json!({"after": cursor})).unwrap_err();
        assert_eq!(error.kind, "stale_cursor");
        assert!(error.retry);
    }
    for (a, b) in [(&a, &b), (&a, &a)] {
        let error =
            audit_tool(a, b, json!({"after": {"section": "text", "offset": 999}})).unwrap_err();
        assert_eq!(error.kind, "bad_args");
    }
    assert_readback_pages(&a, &a, 300);
}

#[test]
fn audit_unreferenced_footnote_does_not_depend_on_part_order() {
    let sample = compare_doc(
        &compare_para(
            "",
            r#"<w:r><w:t>脚注在此</w:t><w:footnoteReference w:id="1"/></w:r>"#,
        ),
        &["有引用", "无引用"],
    );
    let b = change_part(&sample, "word/footnotes.xml", |s| {
        let begin = |id| s.find(&format!(r#"<w:footnote w:id="{id}""#)).unwrap();
        let (a, b) = (begin(1), begin(2));
        let end = s[b..].find("</w:footnote>").unwrap() + b + "</w:footnote>".len();
        format!("{}{}{}{}", &s[..a], &s[b..end], &s[a..b], &s[end..])
    });
    assert!(diff(&sample, &b).same_content);
}

#[test]
fn audit_damaged_errors_name_the_input_and_equal_content_is_reported() {
    let a = body(&["文件"]);
    let mut damaged = a.clone();
    damaged.set("word/styles.xml", b"<broken".to_vec());
    for (original, file, role) in [(&damaged, &a, "原样副本"), (&a, &damaged, "站主那份")] {
        let e = audit_tool(original, file, json!({})).unwrap_err();
        assert_eq!(e.kind, "damaged");
        assert!(
            e.message.contains(role) && !e.message.contains("/private/"),
            "{}",
            e.message
        );
    }
    let strict = change_part(&a, "word/document.xml", |s| {
        s.replace(
            "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
            "http://purl.oclc.org/ooxml/wordprocessingml/main",
        )
    });
    let out = audit_tool(&a, &strict, json!({})).unwrap();
    assert_eq!(out.data["same_content"], true);
    let out = audit_tool(&a, &a, json!({})).unwrap();
    assert!(out.text.contains("两份内容一样，没有要读回的改动"));
}

#[test]
fn audit_12_fingerprint_honours_the_callers_cancel_token() {
    let doc = open(&fixture("readback-original"));
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(
        readback::fingerprint(&doc, &cancel).unwrap_err(),
        Error::Cancelled
    );
}

// —— 复核后的修复：Word 另存会抖动的连续量带容差比，不进指纹 ——

fn same_fingerprint(out: &Readback) -> bool {
    out.fingerprint.original == out.fingerprint.file
}

#[test]
fn picture_size_and_crop_compare_with_tolerance_outside_the_fingerprint() {
    let picture = rich_doc();
    let a = change_part(&picture, "word/document.xml", |s| {
        s.replace(
            "<wp:inline>",
            r#"<wp:inline><wp:extent cx="914400" cy="914400"/>"#,
        )
        .replace(
            "</pic:blipFill>",
            r#"<a:srcRect l="10000"/></pic:blipFill>"#,
        )
    });
    let with = |before: &str, after: &str| {
        change_part(&a, "word/document.xml", |s| s.replace(before, after))
    };
    // 72 磅的图：差 0.5 磅、差 1.2 磅（不到 2%）、裁切差 1% 都算没改
    for b in [
        with(r#"cx="914400""#, r#"cx="920750""#),
        with(r#"cy="914400""#, r#"cy="929640""#),
        with(r#"l="10000""#, r#"l="11000""#),
    ] {
        let out = diff(&a, &b);
        assert!(out.same_content && out.text.is_empty(), "{:?}", out.text);
    }
    // 拖大一成、裁切差 3%：指纹不变，清单列出，same_content 为 false
    for (b, note) in [
        (
            with(r#"cx="914400""#, r#"cx="1005840""#),
            "图片显示尺寸变了",
        ),
        (with(r#"l="10000""#, r#"l="13000""#), "图片裁切变了"),
    ] {
        let out = diff(&a, &b);
        assert!(!out.same_content && same_fingerprint(&out));
        assert_eq!(out.text.len(), 1, "{:?}", out.text);
        assert_eq!(out.text[0].note.as_deref(), Some(note));
    }
    // VML 的尺寸 Word 另存会取整到整磅（实测 148.85pt → 149pt、404.35pt → 405pt）
    let vml = |w: &str, h: &str| {
        with_parts(&compare_para(
            "",
            &format!(
                r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:{w};height:{h}"><v:imagedata r:id="rIdImg"/></v:shape></w:pict></w:r>"#
            ),
        ))
    };
    let original = vml("148.85pt", "18.6pt");
    assert!(diff(&original, &vml("149pt", "19pt")).same_content);
    let a = vml("404.35pt", "104.85pt");
    assert!(diff(&a, &vml("405pt", "105pt")).same_content);
    let out = diff(&original, &vml("160pt", "20pt"));
    assert!(!out.same_content && same_fingerprint(&out));
}

#[test]
fn table_column_widths_compare_with_tolerance_and_count_changes_the_fingerprint() {
    let table = |cols: &[u32]| {
        let grid: String = cols
            .iter()
            .map(|w| format!(r#"<w:gridCol w:w="{w}"/>"#))
            .collect();
        compare_doc(
            &format!(
                r#"<w:tbl><w:tblPr/><w:tblGrid>{grid}</w:tblGrid><w:tr><w:tc><w:tcPr/><w:p><w:r><w:t>区域</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
            ),
            &[],
        )
    };
    let a = table(&[3137, 3137, 3137]);
    // 实测 Word 另存把 3137 写成 3138
    assert!(diff(&a, &table(&[3138, 3137, 3137])).same_content);
    assert!(diff(&a, &table(&[3160, 3137, 3137])).same_content);
    let out = diff(&a, &table(&[3200, 3137, 3137]));
    assert!(!out.same_content && same_fingerprint(&out));
    assert_eq!(out.format.len(), 1);
    assert_eq!(out.format[0].changes[0].prop, "table_columns");
    let out = diff(&a, &table(&[3137, 3137, 3137, 3137]));
    assert!(!out.same_content && !same_fingerprint(&out));
    assert_eq!(out.format[0].changes[0].prop, "table_columns");
}

#[test]
fn comment_that_did_not_move_keeps_its_place_after_edits_before_it() {
    let a = engine_word::samples::readback::comment_anchor(false);
    let above = change_part(&a, "word/document.xml", |s| {
        s.replacen(
            "<w:body>",
            "<w:body><w:p><w:r><w:t>新加的一段</w:t></w:r></w:p>",
            1,
        )
    });
    let prefix = change_part(&a, "word/document.xml", |s| {
        s.replacen(
            "<w:commentRangeStart",
            "<w:r><w:t>前面加字</w:t></w:r><w:commentRangeStart",
            1,
        )
    });
    for b in [above, prefix] {
        let out = diff(&a, &b);
        let c = &out.comments[0];
        assert!(!c.new && !c.moved, "{c:?}");
    }
    // 真挪到另一处相同的字上，照旧算挪了
    let moved = diff(&a, &engine_word::samples::readback::comment_anchor(true));
    assert!(moved.comments[0].moved);
}

#[test]
fn many_inserted_paragraphs_in_a_large_gap_keep_every_pair() {
    let make = |word: &str, insert: usize| {
        let mut v = vec!["开头完全相同".to_string()];
        for i in 1..=3000 {
            if i == 101 {
                for k in 0..insert {
                    v.push(format!("第临时{k}项预算为新值"));
                }
            }
            v.push(format!("第{i}项预算为{word}值。"));
        }
        v.push("末尾完全相同".into());
        body(&v.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let a = make("旧", 0);
    for n in [20, 40] {
        let out = readback::run(
            &open(&a),
            &open(&make("新", n)),
            &Options { limit: 3000 },
            &Cancel::new(),
        )
        .unwrap();
        assert_eq!(
            (out.counts.changed, out.counts.added, out.counts.deleted),
            (3000, n, 0)
        );
        let wrong = out
            .text
            .iter()
            .filter(|t| t.kind == Kind::Changed && t.spans.iter().any(|s| s.before != "旧"))
            .count();
        assert_eq!(wrong, 0, "插入 {n} 段");
    }
}

#[test]
fn editing_text_before_a_link_does_not_report_its_range() {
    let link = r#"<w:hyperlink r:id="rIdLink"><w:r><w:t>详情</w:t></w:r></w:hyperlink>"#;
    let mk = |lead: &str| with_parts(&compare_para("", &format!("{}{link}", compare_run(lead))));
    let out = diff(&mk("请看"), &mk("请参看"));
    assert_eq!(out.text.len(), 1);
    assert_eq!(out.text[0].note, None);
}

#[test]
fn table_properties_follow_tables_and_cells_not_their_first_paragraph() {
    let a = compare_doc(&compare_table(&[&["甲", "乙"], &["丙", "丁"]]), &[]);
    let top = compare_doc(
        &compare_table(&[&["新一", "新二"], &["甲", "乙"], &["丙", "丁"]]),
        &[],
    );
    let cell = |t: &str| {
        t.replacen(
            "</w:tcPr>",
            "</w:tcPr><w:p><w:r><w:t>格首新段</w:t></w:r></w:p>",
            1,
        )
    };
    let first = compare_doc(&cell(&compare_table(&[&["甲", "乙"], &["丙", "丁"]])), &[]);
    for b in [top, first] {
        let out = diff(&a, &b);
        assert!(out.format.is_empty(), "{:?}", out.format);
    }
    // 列宽真改了，第一格开头又加了一段：照样列出列宽
    let wider = compare_doc(
        &cell(&compare_table(&[&["甲", "乙"], &["丙", "丁"]])).replacen(
            r#"<w:gridCol w:w="3000"/>"#,
            r#"<w:gridCol w:w="4000"/>"#,
            1,
        ),
        &[],
    );
    let out = diff(&a, &wider);
    let changes: Vec<_> = out.format.iter().flat_map(|f| &f.changes).collect();
    assert_eq!(changes.len(), 1, "{:?}", out.format);
    assert_eq!(changes[0].prop, "table_columns");
    assert!(!changes[0].after.contains("未设置"));
}

fn numbered(nums: &str, ids: &[u32]) -> Package {
    let paras: String = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            compare_para(
                &format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#),
                &compare_run(&format!("第{}项", i + 1)),
            )
        })
        .collect();
    let mut pkg = with_parts(&paras);
    pkg.set("word/numbering.xml", format!(r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>{nums}</w:numbering>"#).into_bytes());
    pkg
}

#[test]
fn restart_and_continue_numbering_are_read_back() {
    let one = r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let restart = r#"<w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#;
    let a = numbered(one, &[1, 1, 1, 1, 1]);
    let b = numbered(&format!("{one}{restart}"), &[1, 1, 1, 2, 2]);
    let out = diff(&a, &b);
    assert!(!out.same_content);
    let rows: Vec<_> = out
        .format
        .iter()
        .flat_map(|f| f.changes.iter().map(move |c| (f.para, c.prop)))
        .collect();
    assert_eq!(rows, [(4, "list")], "{:?}", out.format);
    // 继续编号：反过来
    let out = diff(&b, &a);
    assert_eq!(out.format.len(), 1, "{:?}", out.format);
    // Word 另存会重编 numId：编号的样子不变就算没改
    let renumbered = numbered(
        &format!(
            "{}{}",
            one.replace(r#"w:numId="1""#, r#"w:numId="7""#),
            restart.replace(r#"w:numId="2""#, r#"w:numId="3""#)
        ),
        &[7, 7, 7, 3, 3],
    );
    assert!(diff(&b, &renumbered).same_content);
}

#[test]
fn hanging_in_characters_ignores_left_twips_as_word_does() {
    // 实测 Word：有悬挂字符数时左缩进 = 左缩进字符数 + 悬挂量，left 的 twips 不管；
    // 另存写成 left=480 hanging=480（12 磅字、2 字符），左缩进字符数为 200 时 left=960
    let doc = |ind: &str| body_with(&format!("<w:ind {ind}/>"));
    let a = doc(r#"w:left="1283" w:hangingChars="200" w:hanging="643""#);
    for b in [
        r#"w:left="480" w:hangingChars="200" w:hanging="480""#,
        r#"w:left="1293" w:hangingChars="200" w:hanging="653""#,
        r#"w:left="0" w:hangingChars="200" w:hanging="0""#,
    ] {
        assert!(diff(&a, &doc(b)).same_content, "{b}");
    }
    let out = diff(
        &a,
        &doc(r#"w:leftChars="200" w:left="960" w:hangingChars="200" w:hanging="480""#),
    );
    assert_eq!(out.format[0].changes[0].prop, "indent_left");
    assert_eq!(out.format[0].changes[0].after, "2 字符");
    // 没有悬挂字符数时 left 照比
    let out = diff(
        &doc(r#"w:left="720" w:firstLineChars="200" w:firstLine="400""#),
        &doc(r#"w:left="1440" w:firstLineChars="200" w:firstLine="480""#),
    );
    assert_eq!(out.format[0].changes[0].prop, "indent_left");
}

#[test]
fn new_character_and_paragraph_formats_are_effective() {
    let a = body(&["文字"]);
    for (prop, xml, shown) in [
        ("char_spacing", r#"<w:spacing w:val="25"/>"#, "1.25 磅"),
        ("char_scale", r#"<w:w w:val="80"/>"#, "80%"),
        ("char_position", r#"<w:position w:val="-3"/>"#, "-1.5 磅"),
        (
            "shading",
            r#"<w:shd w:val="clear" w:fill="FF0000"/>"#,
            "#FF0000",
        ),
        (
            "char_border",
            r#"<w:bdr w:val="single" w:sz="8" w:color="FF0000"/>"#,
            "1 磅",
        ),
    ] {
        let b = compare_doc(
            &compare_para(
                "",
                &format!(r#"<w:r><w:rPr>{xml}</w:rPr><w:t>文字</w:t></w:r>"#),
            ),
            &[],
        );
        let out = diff(&a, &b);
        assert_ne!(out.fingerprint.original, out.fingerprint.file, "{prop}");
        assert_eq!(out.format[0].changes.len(), 1);
        let c = &out.format[0].changes[0];
        assert_eq!(c.prop, prop);
        assert!(c.after.contains(shown), "{:?}", c);
        assert!(diff(&b, &b).same_content);
    }
    for (prop, xml) in [
        ("shading", r#"<w:shd w:fill="FF0000"/>"#.to_string()),
        (
            "border_top",
            r#"<w:pBdr><w:top w:val="single" w:sz="8"/></w:pBdr>"#.to_string(),
        ),
        (
            "border_bottom",
            r#"<w:pBdr><w:bottom w:val="single" w:sz="8"/></w:pBdr>"#.to_string(),
        ),
        (
            "border_left",
            r#"<w:pBdr><w:left w:val="single" w:sz="8"/></w:pBdr>"#.to_string(),
        ),
        (
            "border_right",
            r#"<w:pBdr><w:right w:val="single" w:sz="8"/></w:pBdr>"#.to_string(),
        ),
        (
            "border_between",
            r#"<w:pBdr><w:between w:val="single" w:sz="8"/></w:pBdr>"#.to_string(),
        ),
    ] {
        let b = compare_doc(&compare_para(&xml, &compare_run("文字")), &[]);
        let out = diff(&a, &b);
        assert_ne!(out.fingerprint.original, out.fingerprint.file, "{prop}");
        assert_eq!(out.format[0].changes.len(), 1);
        assert_eq!(out.format[0].changes[0].prop, prop);
    }
    let b = compare_doc(
        &compare_para(
            r#"<w:shd w:val="clear" w:color="auto" w:fill="auto"/><w:pBdr><w:top w:val="nil"/></w:pBdr>"#,
            r#"<w:r><w:rPr><w:spacing w:val="0"/><w:w w:val="100"/><w:position w:val="0"/><w:shd w:val="none"/><w:bdr w:val="none"/></w:rPr><w:t>文字</w:t></w:r>"#,
        ),
        &[],
    );
    assert!(diff(&a, &b).same_content);
}

#[test]
fn conditional_table_format_and_look_are_effective() {
    let a = compare_doc(
        &compare_table(&[
            &["甲", "乙", "丙"],
            &["丁", "戊", "己"],
            &["庚", "辛", "壬"],
        ]),
        &[],
    );
    let a = change_part(&a, "word/document.xml", |s| {
        s.replace(
            "<w:tblPr>",
            r#"<w:tblPr><w:tblStyle w:val="TestTable"/><w:tblLook w:firstRow="1" w:noVBand="1"/>"#,
        )
    });
    let a = change_part(&a, "word/styles.xml", |s| {
        s.replace("</w:styles>", r#"<w:style w:type="table" w:styleId="TestTable"><w:name w:val="测试表格"/><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr><w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:fill="FF0000"/></w:tcPr></w:tblStylePr></w:style></w:styles>"#)
    });
    let b = change_part(&a, "word/document.xml", |s| {
        s.replace("w:firstRow=\"1\"", "w:firstRow=\"0\"")
    });
    let out = diff(&a, &b);
    assert_ne!(out.fingerprint.original, out.fingerprint.file);
    assert_eq!(
        out.format
            .iter()
            .flat_map(|f| &f.changes)
            .filter(|c| c.prop == "bold" && c.after == "不加粗")
            .count(),
        3
    );
    assert_eq!(
        out.format
            .iter()
            .flat_map(|f| &f.changes)
            .filter(|c| c.prop == "table_look")
            .count(),
        1
    );
    assert!(
        out.format
            .iter()
            .flat_map(|f| &f.changes)
            .any(|c| c.prop == "cell_shading")
    );
    let saved = change_part(&a, "word/document.xml", |s| {
        s.replace(r#"w:firstRow="1" w:noVBand="1""#, r#"w:val="0420""#)
            .replace("<w:tcPr>", r#"<w:tcPr><w:cnfStyle w:val="000000000000"/>"#)
    });
    assert!(diff(&a, &saved).same_content);
}

#[test]
fn cell_borders_use_grid_edges_and_precedence() {
    let a = compare_doc(&compare_table(&[&["甲", "乙"], &["丙", "丁"]]), &[]);
    let b = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:tblPr>", r#"<w:tblPr><w:tblBorders><w:top w:val="single" w:sz="8"/><w:bottom w:val="single" w:sz="8"/><w:left w:val="single" w:sz="8"/><w:right w:val="single" w:sz="8"/><w:insideH w:val="double" w:sz="16"/><w:insideV w:val="double" w:sz="16"/></w:tblBorders><w:shd w:fill="FF0000"/>"#)
    });
    let out = diff(&a, &b);
    assert_ne!(out.fingerprint.original, out.fingerprint.file);
    assert_eq!(out.format.len(), 4);
    let first = &out.format[0].changes;
    for (side, shown) in [
        ("cell_border_top", "1 磅"),
        ("cell_border_left", "1 磅"),
        ("cell_border_bottom", "2 磅"),
        ("cell_border_right", "2 磅"),
        ("cell_shading", "#FF0000"),
    ] {
        assert!(
            first
                .iter()
                .any(|c| c.prop == side && c.after.contains(shown)),
            "{side}: {first:?}"
        );
    }
    let saved = change_part(&b, "word/document.xml", |s| {
        s.replacen("<w:tcPr>", r#"<w:tcPr><w:tcBorders><w:top w:val="single" w:sz="8" w:color="auto"/><w:right w:val="double" w:sz="16" w:space="0"/></w:tcBorders><w:shd w:val="clear" w:color="auto" w:fill="FF0000"/>"#, 1)
    });
    assert!(diff(&b, &saved).same_content);
}

#[test]
fn new_style_formats_are_attributed_and_uniform() {
    let a = fixture("readback-original");
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(r#"<w:spacing w:line="360" w:lineRule="auto"/>"#, r#"<w:spacing w:line="360" w:lineRule="auto"/><w:shd w:fill="FF0000"/><w:pBdr><w:top w:val="single" w:sz="8"/></w:pBdr>"#)
    });
    let out = diff(&a, &b);
    assert_eq!(out.styles.len(), 1);
    assert_eq!(out.styles[0].changes.len(), 2);
    assert!(out.format.is_empty());
    let a = body(&["甲乙", "丙丁"]);
    let b = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:r>", r#"<w:r><w:rPr><w:spacing w:val="20"/></w:rPr>"#)
    });
    assert!(
        diff(&a, &b)
            .uniform
            .iter()
            .any(|u| u.prop == "char_spacing")
    );
}

#[test]
fn new_style_formats_keep_character_and_paragraph_shading_separate() {
    let a = fixture("readback-original");
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(
        r#"<w:spacing w:line="360" w:lineRule="auto"/></w:pPr>"#,
        r#"<w:spacing w:line="360" w:lineRule="auto"/><w:shd w:fill="FF0000"/></w:pPr><w:rPr><w:shd w:fill="00FF00"/><w:spacing w:val="5"/><w:w w:val="90"/><w:position w:val="2"/><w:bdr w:val="single" w:sz="4"/></w:rPr>"#,
    )
    });
    let out = diff(&a, &b);
    assert_eq!(out.styles.len(), 1);
    assert_eq!(out.styles[0].changes.len(), 6);
    assert_eq!(
        out.styles[0]
            .changes
            .iter()
            .filter(|c| c.prop == "shading")
            .count(),
        2
    );
    assert!(out.format.is_empty());
    let c = change_part(&b, "word/document.xml", |s| {
        s.replacen(
            r#"<w:pStyle w:val="ReportBody"/>"#,
            r#"<w:pStyle w:val="ReportBody"/><w:shd w:val="nil"/>"#,
            1,
        )
    });
    let out = diff(&b, &c);
    assert_eq!(out.format.len(), 1);
    assert_eq!(out.format[0].changes[0].after, "无");
}

#[test]
fn decorative_values_normalize_colors_but_keep_patterns_and_border_flags() {
    let p = |xml: &str| {
        compare_doc(
            &compare_para(
                "",
                &format!("<w:r><w:rPr>{xml}</w:rPr><w:t>甲乙</w:t></w:r>"),
            ),
            &[],
        )
    };
    let mut themed = p(
        r#"<w:shd w:val="clear" w:themeFill="accent1" w:fill="AAAAAA"/><w:bdr w:val="single" w:sz="8" w:themeColor="accent1"/>"#,
    );
    themed.set("word/theme/theme1.xml", br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#.to_vec());
    let explicit = p(
        r#"<w:shd w:fill="ff0000" w:color="auto"/><w:bdr w:val="single" w:sz="08" w:color="ff0000" w:space="0" w:shadow="0" w:frame="false"/>"#,
    );
    assert!(diff(&themed, &explicit).same_content);
    let pattern = p(
        r#"<w:shd w:fill="FF0000" w:val="pct20" w:color="000000"/><w:bdr w:val="single" w:sz="8" w:color="FF0000" w:shadow="1" w:frame="1"/>"#,
    );
    let out = diff(&explicit, &pattern);
    assert_eq!(out.format[0].changes.len(), 2);
    assert!(
        out.format[0]
            .changes
            .iter()
            .any(|c| c.after.contains("pct20"))
    );
    assert!(
        out.format[0]
            .changes
            .iter()
            .any(|c| c.after.contains("阴影") && c.after.contains("框线"))
    );
    let unresolved = p(r#"<w:shd w:themeFill="accent1" w:themeFillTint="11" w:fill="FF0000"/>"#);
    let other = change_part(&unresolved, "word/document.xml", |s| {
        s.replace("themeFillTint=\"11\"", "themeFillTint=\"22\"")
    });
    assert!(!diff(&unresolved, &other).same_content);
}

#[test]
fn conditional_style_edits_attribute_to_style_and_respect_band_priority() {
    let a = compare_doc(
        &compare_table(&[
            &["甲", "乙", "丙"],
            &["丁", "戊", "己"],
            &["庚", "辛", "壬"],
            &["子", "丑", "寅"],
        ]),
        &[],
    );
    let a = change_part(&a, "word/document.xml", |s| {
        s.replace(
            "<w:tblPr>",
            r#"<w:tblPr><w:tblStyle w:val="ChildTable"/><w:tblLook w:val="00A0"/>"#,
        )
    });
    let a = change_part(&a, "word/styles.xml", |s| {
        s.replace("</w:styles>", r#"
<w:style w:type="table" w:styleId="BaseTable">
<w:name w:val="基础表格"/>
<w:tblPr><w:tblStyleRowBandSize w:val="2"/><w:tblStyleColBandSize w:val="2"/></w:tblPr>
<w:tblStylePr w:type="band1Vert"><w:tcPr><w:shd w:fill="FF0000"/></w:tcPr></w:tblStylePr>
<w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:fill="00FF00"/><w:tcBorders><w:bottom w:val="single" w:sz="8"/></w:tcBorders></w:tcPr></w:tblStylePr>
<w:tblStylePr w:type="firstCol"><w:rPr><w:b/></w:rPr></w:tblStylePr>
<w:tblStylePr w:type="firstRow"><w:rPr><w:b w:val="0"/></w:rPr></w:tblStylePr>
<w:tblStylePr w:type="nwCell"><w:rPr><w:b/></w:rPr></w:tblStylePr>
</w:style><w:style w:type="table" w:styleId="ChildTable"><w:name w:val="子表格"/><w:basedOn w:val="BaseTable"/>
<w:tblStylePr w:type="band1Vert"><w:tcPr><w:shd w:fill="FFFF00"/></w:tcPr></w:tblStylePr>
</w:style></w:styles>"#)
    });
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace("00FF00", "0000FF")
            .replace("w:sz=\"8\"", "w:sz=\"16\"")
    });
    let out = diff(&a, &b);
    assert_eq!(out.styles.len(), 1);
    assert_eq!(out.styles[0].id, "BaseTable");
    assert!(
        out.styles[0]
            .changes
            .iter()
            .any(|c| c.prop == "cell_shading" && c.after == "#0000FF")
    );
    assert!(
        out.styles[0]
            .changes
            .iter()
            .any(|c| c.prop == "cell_border_bottom")
    );
    assert!(out.format.is_empty());
    let direct = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:tcPr>", r#"<w:tcPr><w:shd w:fill="00FF00"/>"#)
    });
    let out = diff(&a, &direct);
    // 前两行镶边的六格原来就是绿色；其余六格才有改动。
    assert_eq!(
        out.format
            .iter()
            .flat_map(|f| &f.changes)
            .filter(|c| c.prop == "cell_shading")
            .count(),
        6
    );
    let no_corner = change_part(&a, "word/styles.xml", |s| {
        s.replace(
            r#"<w:tblStylePr w:type="nwCell"><w:rPr><w:b/></w:rPr></w:tblStylePr>"#,
            "",
        )
    });
    let out = diff(&a, &no_corner);
    assert_eq!(out.styles.len(), 1);
    assert!(
        out.styles[0]
            .changes
            .iter()
            .any(|c| c.prop == "bold" && c.after == "不加粗")
    );
    assert!(out.format.is_empty());
}

#[test]
fn merged_cells_and_row_exceptions_use_the_declared_edges() {
    let row = |first: &str, second: &str, exception: &str| {
        format!(
            r#"<w:tr>{exception}<w:tc><w:tcPr><w:gridSpan w:val="2"/>{first}</w:tcPr>{}</w:tc><w:tc><w:tcPr>{second}</w:tcPr>{}</w:tc></w:tr>"#,
            compare_para(
                "",
                &compare_run(if first.contains("restart") {
                    "甲"
                } else {
                    "丙"
                })
            ),
            compare_para(
                "",
                &compare_run(if exception.is_empty() { "乙" } else { "丁" })
            )
        )
    };
    let a = compare_doc(
        &format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid>{}{}</w:tbl>"#,
            row(r#"<w:vMerge w:val="restart"/>"#, "", ""),
            row("<w:vMerge/>", "", "<w:tblPrEx/>")
        ),
        &[],
    );
    let b = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:tblPr/>", r#"<w:tblPr><w:tblBorders><w:top w:val="single" w:sz="8"/><w:bottom w:val="single" w:sz="8"/><w:insideH w:val="double" w:sz="16"/><w:insideV w:val="double" w:sz="16"/></w:tblBorders></w:tblPr>"#).replace("<w:tblPrEx/>", r#"<w:tblPrEx><w:tblBorders><w:insideH w:val="dotted" w:sz="24"/></w:tblBorders></w:tblPrEx>"#)
    });
    let out = diff(&a, &b);
    let get = |para, prop| {
        out.format
            .iter()
            .find(|f| f.para == para)
            .unwrap()
            .changes
            .iter()
            .find(|c| c.prop == prop)
            .unwrap()
            .after
            .as_str()
    };
    assert!(get(1, "cell_border_bottom").contains("1 磅"));
    assert!(get(1, "cell_border_right").contains("2 磅"));
    assert!(get(2, "cell_border_bottom").contains("2 磅"));
    assert!(get(4, "cell_border_top").contains("3 磅"));
    let c = change_part(&b, "word/document.xml", |s| {
        s.replacen(
            "<w:tcPr>",
            r#"<w:tcPr><w:tcBorders><w:bottom w:val="nil"/></w:tcBorders>"#,
            1,
        )
    });
    assert!(
        diff(&b, &c).format[0]
            .changes
            .iter()
            .any(|c| c.prop == "cell_border_bottom" && c.after == "无")
    );
}

#[test]
fn inherited_table_look_is_attributed_to_its_style() {
    let a = compare_doc(&compare_table(&[&["甲", "乙"], &["丙", "丁"]]), &[]);
    let a = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:tblPr>", r#"<w:tblPr><w:tblStyle w:val="TestTable"/>"#)
    });
    let a = change_part(&a, "word/styles.xml", |s| {
        s.replace("</w:styles>", r#"<w:style w:type="table" w:styleId="TestTable"><w:name w:val="测试表格"/><w:tblPr><w:tblLook w:val="0000"/></w:tblPr></w:style></w:styles>"#)
    });
    let b = change_part(&a, "word/styles.xml", |s| {
        s.replace(r#"w:val="0000""#, r#"w:val="0420""#)
    });
    let out = diff(&a, &b);
    assert_eq!(out.styles.len(), 1);
    assert_eq!(out.styles[0].changes[0].prop, "table_look");
    assert!(out.format.is_empty());
}

/// 真 Word 验过（2026-12-20）：没写 `w:tblLook` 的表格照样套首行的条件格式，原样另存补写的是 04A0。
#[test]
fn table_without_look_reads_as_words_default() {
    let a = compare_doc(
        &compare_table(&[&["甲", "乙"], &["丙", "丁"], &["戊", "己"]]),
        &[],
    );
    let a = change_part(&a, "word/document.xml", |s| {
        s.replace("<w:tblPr>", r#"<w:tblPr><w:tblStyle w:val="TestTable"/>"#)
    });
    let a = change_part(&a, "word/styles.xml", |s| {
        s.replace("</w:styles>", r#"<w:style w:type="table" w:styleId="TestTable"><w:name w:val="测试表格"/><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr></w:style></w:styles>"#)
    });
    let look = |value: &str| {
        change_part(&a, "word/document.xml", |s| {
            s.replace(
                r#"<w:tblStyle w:val="TestTable"/>"#,
                &format!(r#"<w:tblStyle w:val="TestTable"/><w:tblLook {value}/>"#),
            )
        })
    };
    let saved = look(
        r#"w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1""#,
    );
    let out = diff(&a, &saved);
    assert!(out.same_content, "{:?}", out.format);
    assert_eq!(out.fingerprint.original, out.fingerprint.file);
    let off = diff(&a, &look(r#"w:val="0000""#));
    assert!(!off.same_content);
    assert_eq!(
        off.format
            .iter()
            .flat_map(|f| &f.changes)
            .filter(|c| c.prop == "bold" && c.after == "不加粗")
            .count(),
        2
    );
}

/// 落在同一处的两条批注，Word 另存时会换先后；回复跟着它回的那条走。
#[test]
fn comments_on_the_same_spot_may_swap_places() {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let body = compare_para(
        "",
        r#"<w:commentRangeStart w:id="0"/><w:commentRangeStart w:id="1"/><w:r><w:t>待核对</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#,
    );
    let comment = |id: u8, text: &str| {
        format!(
            r#"<w:comment w:id="{id}" w:author="审核" w:date="2026-01-0{}T08:00:00Z"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:comment>"#,
            id + 1
        )
    };
    let with = |comments: String, body: &str| {
        let mut doc = compare_doc(body, &[]);
        doc.set(
            "word/comments.xml",
            format!("<w:comments {w}>{comments}</w:comments>").into_bytes(),
        );
        doc
    };
    let a = with(comment(0, "先说字体") + &comment(1, "再说行距"), &body);
    // 另存以后两条换了先后，编号也跟着换
    let swapped = body
        .replace(r#"w:id="0""#, r#"w:id="9""#)
        .replace(r#"w:id="1""#, r#"w:id="0""#)
        .replace(r#"w:id="9""#, r#"w:id="1""#);
    let b = with(
        comment(1, "再说行距").replace(r#"w:id="1""#, r#"w:id="0""#)
            + &comment(0, "先说字体").replace(r#"w:id="0""#, r#"w:id="1""#),
        &swapped,
    );
    let out = diff(&a, &b);
    assert_eq!(out.fingerprint.original, out.fingerprint.file);
    assert!(out.same_content);
    let edited = change_part(&b, "word/comments.xml", |s| {
        s.replace("再说行距", "再说页边距")
    });
    assert!(!diff(&a, &edited).same_content);
}

/// 真 Word 验过（2026-12-20）：没写页眉的节，Word 当成一个页眉样式的空段来排，另存时有时把它补写出来。
#[test]
fn blank_default_header_is_the_same_as_none() {
    let a = compare_doc(&compare_para("", &compare_run("正文不变")), &[]);
    let a = change_part(&a, "word/styles.xml", |s| {
        s.replace("</w:styles>", r#"<w:style w:type="paragraph" w:styleId="Header"><w:name w:val="header"/><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr></w:pPr></w:style></w:styles>"#)
    });
    let with_header = |paragraph: &str| {
        let mut b = change_part(&a, "word/document.xml", |s| {
            s.replace(
                "<w:sectPr>",
                r#"<w:sectPr><w:headerReference w:type="default" r:id="header"/>"#,
            )
        });
        b = change_part(&b, "word/_rels/document.xml.rels", |s| {
            s.replace("</Relationships>", r#"<Relationship Id="header" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#)
        });
        b.set("word/header1.xml", format!(r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{paragraph}</w:hdr>"#).into_bytes());
        b
    };
    let blank = with_header(r#"<w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr></w:p>"#);
    let out = diff(&a, &blank);
    assert_eq!(out.fingerprint.original, out.fingerprint.file);
    assert!(out.same_content, "{:?}", out.text);
    // 写了字的、换了样式的、带直接格式的空段都不算
    for paragraph in [
        r#"<w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr><w:r><w:t>页眉</w:t></w:r></w:p>"#,
        r#"<w:p/>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Header"/><w:jc w:val="right"/></w:pPr></w:p>"#,
    ] {
        assert!(
            !diff(&a, &with_header(paragraph)).same_content,
            "{paragraph}"
        );
    }
}

/// 嵌入对象的 OLE 文件 Word 每次另存都重写，预览图不变；在原程序里改过的，预览图跟着变。
#[test]
fn embedded_object_counts_its_preview_not_the_rewritten_ole_file() {
    let object = r#"<w:r><w:t>式</w:t></w:r><w:r><w:object><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:70pt;height:20pt"><v:imagedata r:id="rIdPreview"/></v:shape><o:OLEObject xmlns:o="urn:schemas-microsoft-com:office:office" Type="Embed" ProgID="Equation.DSMT4" ObjectID="_1" r:id="rIdOle"/></w:object></w:r>"#;
    let mut a = compare_doc(&compare_para("", object), &[]);
    a = change_part(&a, "word/_rels/document.xml.rels", |s| {
        s.replace("</Relationships>", r#"<Relationship Id="rIdPreview" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.wmf"/><Relationship Id="rIdOle" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="embeddings/oleObject1.bin"/></Relationships>"#)
    });
    a.set("word/media/image1.wmf", b"preview".to_vec());
    a.set(
        "word/embeddings/oleObject1.bin",
        b"ole as written first".to_vec(),
    );
    let mut saved = change_part(&a, "word/document.xml", |s| {
        s.replace(r#"ObjectID="_1""#, r#"ObjectID="_2""#)
    });
    saved.set(
        "word/embeddings/oleObject1.bin",
        b"ole rewritten on save".to_vec(),
    );
    let out = diff(&a, &saved);
    assert_eq!(out.fingerprint.original, out.fingerprint.file);
    assert!(out.same_content, "{:?}", out.text);
    let mut edited = saved.clone();
    edited.set("word/media/image1.wmf", b"new preview".to_vec());
    assert!(!diff(&a, &edited).same_content);
    let other = change_part(&a, "word/document.xml", |s| {
        s.replace("Equation.DSMT4", "Excel.Sheet.12")
    });
    assert!(!diff(&a, &other).same_content);
}

/// Word 另存时会把段首的批注起点挪到段落外面，给没写时间的批注补上 1900-01-01。
#[test]
fn comment_marks_between_paragraphs_and_filled_in_dates_are_the_same() {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let tail = r#"<w:r><w:t>待核对</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#;
    let first = compare_para("", &compare_run("第一段"));
    let inside =
        first.clone() + &compare_para("", &format!(r#"<w:commentRangeStart w:id="0"/>{tail}"#));
    let outside = first + r#"<w:commentRangeStart w:id="0"/>"# + &compare_para("", tail);
    let with = |body: &str, date: &str| {
        let mut doc = compare_doc(body, &[]);
        doc.set(
            "word/comments.xml",
            format!(r#"<w:comments {w}><w:comment w:id="0" w:author="审核"{date}><w:p><w:r><w:t>查一下</w:t></w:r></w:p></w:comment></w:comments>"#).into_bytes(),
        );
        doc
    };
    let a = with(&inside, "");
    let saved = with(&outside, r#" w:date="1900-01-01T00:00:00Z""#);
    let out = diff(&a, &saved);
    assert_eq!(out.fingerprint.original, out.fingerprint.file);
    assert!(out.same_content, "{:?}", out.comments);
    let dated = with(&inside, r#" w:date="2026-01-01T08:00:00Z""#);
    assert!(!diff(&a, &dated).same_content);
}
