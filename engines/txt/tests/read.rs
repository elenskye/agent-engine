//! 读一段（v0.2 Phase 4）：每份能读的生成样本，用很小的 max_chars 顺着 `next` 读到底，
//! 每个字都读到、只读一次、顺序不乱；各种范围的样子。

mod common;

use engine_txt::Options;
use engine_txt::samples;
use engine_txt::testing::{DocumentExt, Excerpt, Span};

/// 去掉位置标记行和空白，留下读到的字（EPUB 的见 `common::body`）。
fn body(e: &Excerpt, epub: bool) -> String {
    if epub {
        return common::body(e);
    }
    e.text
        .split('\n')
        .filter(|l| {
            !(l.starts_with('〔') && l.ends_with('〕'))
                && !(l.starts_with('#') && l.contains(" → "))
        })
        .flat_map(|l| l.chars())
        .filter(|c| !c.is_whitespace())
        .collect()
}

#[test]
fn reading_to_the_end_covers_every_char_once() {
    for s in samples::generate() {
        let Ok(doc) = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()) else {
            continue;
        };
        let want: String = doc
            .units
            .iter()
            .flat_map(|u| u.text.chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        for max in [1, 30, 700, 5000] {
            let mut got = String::new();
            let mut span: Option<Span> = None;
            for round in 0.. {
                let e = doc
                    .read(span.as_ref(), max)
                    .unwrap_or_else(|err| panic!("{} max={max}：{err}", s.name));
                got.push_str(&body(&e, doc.format == engine_txt::Format::Epub));
                match e.next {
                    Some(n) => {
                        assert_ne!(Some(&n), span.as_ref(), "{} max={max} 原地打转", s.name);
                        span = Some(n);
                    }
                    None => break,
                }
                assert!(round < 100_000, "{} 读不完", s.name);
            }
            assert_eq!(got, want, "{} max={max}", s.name);
        }
    }
}

fn doc(name: &str) -> engine_txt::Document {
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == name).unwrap();
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap()
}

#[test]
fn markdown_section_by_path_and_number() {
    let d = doc("notes.md");
    let e = d
        .read(
            Some(&Span::section("一、背景")),
            engine_txt::testing::READ_CHARS,
        )
        .unwrap();
    assert!(
        e.text
            .starts_with("〔第 12 行〕\n## 一、背景\n\n〔第 14–15 行〕\n背景的第一段。")
    );
    assert!(e.text.ends_with("〔第 33 行〕\n> 引用的一句话。"));
    assert_eq!(d.read(Some(&Span::section("1.1")), 100_000).unwrap(), e);
    assert_eq!(
        d.select(&Span::section("Setext 一级标题")).unwrap().len(),
        4
    );
}

#[test]
fn subtitles_by_time() {
    let d = doc("movie.srt");
    let e = d
        .read(
            Some(&Span::time("00:00:03-00:01:03").unwrap()),
            engine_txt::testing::READ_CHARS,
        )
        .unwrap();
    assert_eq!(e.units, 0..3);
    assert!(
        e.text
            .starts_with("#1 00:00:01,000 → 00:00:04,000\n河水在三月里涨起来。")
    );
}

#[test]
fn next_is_ready_to_send_back_as_txt_read_args() {
    let d = doc("novel.txt");
    let e = d.read(None, 100).unwrap();
    let next = serde_json::to_value(e.next.as_ref().unwrap()).unwrap();
    assert_eq!(next, serde_json::json!({ "lines": "3-60" }));
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["units"], serde_json::json!({ "start": 0, "end": 2 }));
}
