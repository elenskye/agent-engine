//! 引擎自己写进文档的字用什么语言（`lang::Lang`）：默认中文、和原来逐字节一样；英文的文档里不剩一个汉字。
#![cfg(feature = "samples")]

use std::collections::BTreeMap;

use engine_word::create::{self, Options};
use engine_word::lang::Lang;
use engine_word::neutral::{self, Block, Doc};
use engine_word::package::Package;
use engine_word::spec::Spec;
use engine_word::{format, plan::Plan, samples};

fn picture(src: &str) -> Block {
    serde_json::from_value(serde_json::json!({
        "type": "picture", "src": src, "width_pt": 60, "height_pt": 40
    }))
    .unwrap()
}

fn document(doc: &Doc, lang: Lang) -> String {
    let media: BTreeMap<String, Vec<u8>> = [("a.png".to_string(), samples::png())].into();
    let out = create::docx(
        doc,
        &Options {
            media,
            lang,
            ..Options::default()
        },
    )
    .unwrap();
    Package::read(&out.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap()
}

fn han(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn doc(headings: bool, lang: Lang) -> Doc {
    let md = if headings {
        "# One\n\ntext ![x](y.png)"
    } else {
        "text ![](y.png)"
    };
    let sources: &[String] = if headings { &["[1] A".into()] } else { &[] };
    let (mut d, notes) = neutral::from_markdown_in(md, sources, lang);
    assert!(notes.is_empty());
    d.look.toc = true;
    d.blocks.push(picture("a.png"));
    d
}

#[test]
fn english_documents_have_no_chinese() {
    let x = document(&doc(true, Lang::En), Lang::En);
    assert!(!han(&x), "{x}");
    for s in ["Contents", "Sources", "[Image: x]", r#"name="Picture 1""#] {
        assert!(x.contains(s), "{s}");
    }
    let x = document(&doc(false, Lang::En), Lang::En);
    assert!(!han(&x), "{x}");
    assert!(x.contains("(No headings; update the field in Word to display the contents.)"));
    assert!(x.contains("[Image]"));
}

#[test]
fn chinese_is_the_default() {
    assert_eq!(Options::default().lang, Lang::Zh);
    let x = document(&doc(true, Lang::Zh), Lang::Zh);
    for s in ["目录", "出处", "[图：x]", r#"name="图片 1""#] {
        assert!(x.contains(s), "{s}");
    }
    let x = document(&doc(false, Lang::Zh), Lang::Zh);
    assert!(x.contains("（没有标题；在 Word 里更新域后显示目录）") && x.contains("[图]"));
}

#[test]
fn written_titles_win() {
    let mut d = neutral::from_markdown("# One", &[]);
    d.blocks.insert(
        0,
        Block::Toc {
            title: Some("Index".into()),
        },
    );
    let x = document(&d, Lang::En);
    assert!(x.contains("Index") && !x.contains("Contents"));
}

#[test]
fn generated_toc_title_follows_the_spec() {
    let before = samples::build_thesis_like();
    let o = engine_word::outline::read(&before).unwrap();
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
    for (toc, want) in [
        (r#"{ "lang": "en" }"#, "Contents"),
        (r#"{ "lang": "zh" }"#, "目  录"),
        (r#"{}"#, "目  录"),
        (r#"{ "lang": "en", "title": "Index" }"#, "Index"),
    ] {
        let spec = Spec::from_json(&format!(
            r#"{{ "name": "目录", "structure": {{ "toc": {toc} }} }}"#
        ))
        .unwrap();
        let mut pkg = before.clone();
        let rep = format::apply_with_plan(&mut pkg, &spec, &plan).unwrap();
        let t = rep.structure.unwrap().toc.unwrap();
        assert_eq!(t.title.as_deref(), Some(want), "{toc}");
        assert!(pkg.get_str("word/document.xml").unwrap().contains(want));
        let after = Package::read(&pkg.write().unwrap()).unwrap();
        let (p, c) = engine_word::verify::verify_all(&before, &after, &spec, &plan).unwrap();
        assert!(p.is_empty(), "{p:?}");
        assert!(
            c.iter()
                .any(|c| c.ok && c.item == "目录：位置" && c.detail.contains(want)),
            "{c:?}"
        );
    }
}
