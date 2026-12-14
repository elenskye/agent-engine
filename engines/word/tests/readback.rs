#![cfg(feature = "samples")]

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
    let value = |p: &Package| readback::fingerprint(&open(p)).unwrap().value;
    let original = value(&a);
    assert!(original.starts_with("wfp1:") && original.len() == 69);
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
        readback::fingerprint(&open(&a)).unwrap(),
        readback::fingerprint(&open(&saved)).unwrap()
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
    let out = diff(&a, &doc("900", "653"));
    assert!(!out.same_content);
    assert_eq!(out.format[0].changes[0].prop, "indent_left");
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
