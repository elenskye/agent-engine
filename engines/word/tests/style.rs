//! 改样式和页面（v0.4 `style`，`word_style` 的底子）。只用合成文档：样式 ID 仿中文版 Word（正文是 `a`、标题 1 是 `1`）。

#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::samples::{self, sid};
use engine_word::spec::TextStyle;
use engine_word::style::{self, PageSet, StyleSet};
use engine_word::{Document, Error, verify};

fn doc(pkg: Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn set(style: &str, json: &str) -> StyleSet {
    StyleSet {
        style: style.into(),
        set: serde_json::from_str::<TextStyle>(json).unwrap(),
    }
}

/// 某个样式在 styles.xml 里的那一段
fn style_block(pkg: &Package, id: &str) -> String {
    let s = pkg.get_str("word/styles.xml").unwrap();
    let at = s.find(&format!(r#"w:styleId="{id}""#)).unwrap();
    let start = s[..at].rfind("<w:style ").unwrap();
    let end = at + s[at..].find("</w:style>").unwrap();
    s[start..end].to_string()
}

#[test]
fn styles_by_display_name_change_and_direct_formatting_goes() {
    let d = doc(samples::build());
    let out = style::apply(
        &d,
        &[
            set("正文", r#"{ "font_latin": "Times New Roman", "font_east_asia": "宋体", "size_pt": 12, "line_spacing": 1.5, "first_line_indent_chars": 2 }"#),
            set("标题 1", r#"{ "font_east_asia": "黑体", "size_pt": 16, "bold": true, "align": "center" }"#),
            set("Caption", r#"{ "italic": true, "color": "333333" }"#),
        ],
        None,
    )
    .unwrap();
    let names: Vec<(&str, &str, bool)> = out
        .styles
        .iter()
        .map(|s| (s.name.as_str(), s.id.as_str(), s.created))
        .collect();
    assert_eq!(
        names,
        [
            ("Normal", sid::NORMAL, false),
            ("heading 1", sid::H1, false),
            ("caption", sid::CAPTION, false)
        ]
    );
    assert!(out.styles[0].paragraphs > 5, "{:?}", out.styles[0]);
    assert!(out.checks.iter().all(|c| c.ok), "{:?}", out.checks);
    assert!(out.checks.iter().any(|c| c.item == "Caption：斜体"));
    assert!(out.runs_cleaned > 0, "正文里有直接写的字体字号");
    let after = Package::read(&out.bytes).unwrap();
    let normal = style_block(&after, sid::NORMAL);
    assert!(
        normal.contains(r#"w:eastAsia="宋体""#) && normal.contains(r#"<w:sz w:val="24"/>"#),
        "{normal}"
    );
    assert!(
        normal.contains(r#"w:line="360" w:lineRule="auto""#),
        "{normal}"
    );
    assert!(style_block(&after, sid::CAPTION).contains("<w:i/>"));
    // 文字一字不差；样式表和正文以外的部件不动
    let p = verify::compare(&d.snapshot().unwrap(), &verify::snapshot(&after).unwrap());
    assert!(p.is_empty(), "{p:?}");
    for part in &out.parts {
        assert!(verify::may_change(part), "不该改的部件：{part}");
    }
    // 代码段落用的是「代码」样式，等宽字体不动；有含义的格式不动
    let body = after.get_str("word/document.xml").unwrap();
    assert_eq!(body.matches(r#"w:ascii="Menlo""#).count(), 3);
    assert!(body.contains("<w:b/>") && body.contains(r#"<w:vertAlign w:val="superscript"/>"#));
}

#[test]
fn missing_builtins_are_created_and_unknown_names_are_listed() {
    let d = doc(samples::build());
    let out = style::apply(
        &d,
        &[
            set("目录 3", r#"{ "size_pt": 10.5 }"#),
            set("参考文献", r#"{ "font_latin": "Times New Roman" }"#),
        ],
        None,
    )
    .unwrap();
    assert!(out.styles.iter().all(|s| s.created), "{:?}", out.styles);
    assert_eq!(out.styles[0].name, "toc 3");
    let e = style::apply(&d, &[set("我的样式", r#"{ "bold": true }"#)], None).unwrap_err();
    assert!(matches!(e, Error::BadSpec(_)));
    assert!(
        e.to_string().contains("我的样式") && e.to_string().contains("heading 1"),
        "{e}"
    );
    let e = style::apply(&d, &[set("Hyperlink", r#"{ "bold": true }"#)], None).unwrap_err();
    assert!(e.to_string().contains("字符样式"), "{e}");
    for (styles, page) in [
        (vec![], None),
        (vec![set("正文", "{}")], None),
        (vec![set("正文", r#"{ "align": "middle" }"#)], None),
        (
            vec![
                set("正文", r#"{ "size_pt": 12 }"#),
                set("Normal", r#"{ "bold": true }"#),
            ],
            None,
        ),
        (
            vec![],
            Some(PageSet {
                paper: Some("B6".into()),
                ..PageSet::default()
            }),
        ),
    ] {
        let e = style::apply(&d, &styles, page.as_ref()).unwrap_err();
        assert!(matches!(e, Error::BadSpec(_)), "{e:?}");
    }
}

#[test]
fn page_size_orientation_and_margins_on_every_section() {
    // real-like：Letter 纸、两节
    let d = doc(samples::build_real_like());
    let page: PageSet = serde_json::from_str(
        r#"{ "paper": "A4", "margins_cm": { "top": 3, "left": 2.5 }, "gutter_cm": 1 }"#,
    )
    .unwrap();
    let out = style::apply(&d, &[], Some(&page)).unwrap();
    assert_eq!(out.sections, 2);
    assert_eq!(out.parts, ["word/document.xml"]);
    let after = Package::read(&out.bytes).unwrap();
    let x = after.get_str("word/document.xml").unwrap();
    assert_eq!(x.matches(r#"w:w="11906" w:h="16838""#).count(), 2, "{x}");
    assert_eq!(x.matches(r#"w:top="1701""#).count(), 2);
    // 横过来：宽高对调、写上 orient
    let land: PageSet = serde_json::from_str(r#"{ "orientation": "landscape" }"#).unwrap();
    let out = style::apply(&doc(after), &[], Some(&land)).unwrap();
    let x = Package::read(&out.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert_eq!(
        x.matches(r#"w:w="16838" w:h="11906" w:orient="landscape""#)
            .count(),
        2,
        "{x}"
    );
    assert!(out.checks.iter().all(|c| c.ok));
    // 页边距跟着纸转（和 Word 一样：上←右、右←下、下←左、左←上），转回来又是原样
    let margins = |x: &str| -> Vec<(String, String)> {
        let at = x.find("<w:pgMar ").unwrap();
        let tag = &x[at..at + x[at..].find("/>").unwrap()];
        ["top", "right", "bottom", "left"]
            .iter()
            .map(|k| {
                let a = tag.find(&format!(" w:{k}=\"")).unwrap() + k.len() + 5;
                (
                    k.to_string(),
                    tag[a..a + tag[a..].find('"').unwrap()].to_string(),
                )
            })
            .collect()
    };
    let before = margins(
        &Package::read(&style::apply(&d, &[], Some(&page)).unwrap().bytes)
            .unwrap()
            .get_str("word/document.xml")
            .unwrap(),
    );
    let turned = margins(&x);
    let get = |m: &[(String, String)], k: &str| m.iter().find(|(a, _)| a == k).unwrap().1.clone();
    for (k, from) in [
        ("top", "right"),
        ("right", "bottom"),
        ("bottom", "left"),
        ("left", "top"),
    ] {
        assert_eq!(get(&turned, k), get(&before, from), "{k}");
    }
    assert!(out.checks.iter().any(|c| c.item.contains("跟着转") && c.ok));
    let port: PageSet = serde_json::from_str(r#"{ "orientation": "portrait" }"#).unwrap();
    let back = style::apply(&Document::open(&out.bytes).unwrap(), &[], Some(&port)).unwrap();
    let back = margins(
        &Package::read(&back.bytes)
            .unwrap()
            .get_str("word/document.xml")
            .unwrap(),
    );
    assert_eq!(back, before);
}

#[test]
fn applying_twice_changes_nothing_more() {
    let d = doc(samples::build_thesis_like());
    let styles = [
        set("正文", r#"{ "font_east_asia": "宋体", "size_pt": 12 }"#),
        set("标题 2", r#"{ "space_before_pt": 12 }"#),
    ];
    let once = style::apply(&d, &styles, None).unwrap();
    let twice = style::apply(&Document::open(&once.bytes).unwrap(), &styles, None).unwrap();
    assert!(twice.parts.is_empty(), "第二次又改了：{:?}", twice.parts);
    assert_eq!(twice.runs_cleaned + twice.paragraphs_cleaned, 0);
}
