//! 每份生成样本的格式和编码；纯文本的文字、分段和行号。Markdown、字幕的细节见 `markdown.rs`、`subtitles.rs`。

use engine_txt::samples::{self, Sample};
use engine_txt::{Format, Loc, Options};

fn read(s: &Sample) -> Result<engine_txt::Document, engine_txt::Error> {
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default())
}

#[test]
fn every_sample_reads_as_expected() {
    for s in samples::generate() {
        // EPUB 的样本在 `epub.rs` 里核对
        if engine_txt::detect(Some(s.name), &s.bytes) == Ok(Format::Epub) {
            continue;
        }
        let got = read(&s);
        if let Some(kind) = s.expect.error {
            let err = got.expect_err(s.name);
            assert_eq!(err.kind(), kind, "{}：{err}", s.name);
            continue;
        }
        let want = s.expect.format.unwrap();
        // 编码：所有文字类样本都先核对解码。
        if let Some(name) = s.expect.encoding {
            let d =
                engine_txt::decode(&s.bytes, None).unwrap_or_else(|e| panic!("{}：{e}", s.name));
            assert_eq!(d.encoding.name, name, "{} 的编码", s.name);
            assert_eq!(Some(d.encoding.by), s.expect.by, "{} 的认法", s.name);
            if want == Format::Text {
                assert_eq!(Some(&d.text), s.expect.text.as_ref(), "{} 的文字", s.name);
            }
        }
        match want {
            Format::Text => {
                let doc = got.unwrap_or_else(|e| panic!("{}：{e}", s.name));
                assert_eq!(doc.format, Format::Text);
                let enc = doc.meta.encoding.as_ref().unwrap();
                assert_eq!(Some(enc.name.as_str()), s.expect.encoding, "{}", s.name);
                assert_eq!(doc.meta.bytes, s.bytes.len() as u64);
                check_units(&s, &doc);
            }
            Format::Markdown | Format::Subtitles => {
                let doc = got.unwrap_or_else(|e| panic!("{}：{e}", s.name));
                assert_eq!(doc.format, want, "{}", s.name);
                assert!(!doc.units.is_empty(), "{}", s.name);
            }
            // RTF 只在 macOS 上读：转出来的文字照 txt 分段
            Format::Rtf if cfg!(target_os = "macos") => {
                let doc = got.unwrap_or_else(|e| panic!("{}：{e}", s.name));
                assert_eq!(doc.format, Format::Rtf);
                assert_eq!(doc.meta.encoding, None);
                let text: Vec<&str> = doc.units.iter().map(|u| u.text.as_str()).collect();
                assert_eq!(
                    format!("{}\n", text.join("\n")),
                    *s.expect.text.as_ref().unwrap(),
                    "{}",
                    s.name
                );
                assert_eq!(doc.units.len(), 3);
                assert_eq!(doc.units[1].loc, Loc::Lines { first: 2, last: 2 });
            }
            // 别处的 RTF
            _ => assert_eq!(got.expect_err(s.name).kind(), "unsupported", "{}", s.name),
        }
    }
}

/// 单元按原文顺序、行号递增不重叠，每个单元的文字就在它说的那几行里。
fn check_units(s: &Sample, doc: &engine_txt::Document) {
    let text = s.expect.text.as_ref().unwrap();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut prev_last = 0;
    for u in &doc.units {
        // 认出章回的（`chapters*.txt`）位置是章回 + 第几段 + 行号
        let (Loc::Lines { first, last } | Loc::Section { first, last, .. }) = u.loc else {
            panic!("{} 的位置不是行号", s.name)
        };
        assert!(first >= prev_last && first <= last, "{} 的行号乱了", s.name);
        assert!(first > prev_last || last == first, "{} 的行号重叠", s.name);
        prev_last = last;
        let span = lines[first as usize - 1..last as usize].join("\n");
        assert!(
            span.contains(&u.text),
            "{} 第 {first}–{last} 行里没有这段",
            s.name
        );
        assert!(!u.text.trim().is_empty());
    }
    assert_eq!(
        doc.meta.lines as usize,
        if text.is_empty() {
            0
        } else {
            lines.len() - usize::from(text.ends_with('\n'))
        }
    );
}

#[test]
fn paragraph_counts() {
    let all = samples::generate();
    let count = |name: &str| {
        read(all.iter().find(|s| s.name == name).unwrap())
            .unwrap()
            .units
            .len()
    };
    assert_eq!(count("utf8.txt"), 4);
    assert_eq!(count("big5.txt"), 3);
    assert_eq!(count("empty.txt"), 0);
    // 没有空行、行首缩进的小说：一行一段。
    assert_eq!(count("novel.txt"), 60);
    // 一行约 6000 字：按句末切成 3–4 块。
    assert!((3..=4).contains(&count("long-line.txt")));
}

#[test]
fn newline_style_is_recorded() {
    use engine_txt::Newline;
    let all = samples::generate();
    let nl = |name: &str| {
        read(all.iter().find(|s| s.name == name).unwrap())
            .unwrap()
            .meta
            .newline
    };
    assert_eq!(nl("utf8.txt"), Some(Newline::Lf));
    assert_eq!(nl("crlf.txt"), Some(Newline::Crlf));
    assert_eq!(nl("cr.txt"), Some(Newline::Cr));
    assert_eq!(nl("mixed-newlines.txt"), Some(Newline::Mixed));
    assert_eq!(nl("empty.txt"), None);
}

#[test]
fn locate_narrows_to_the_line_of_a_hit() {
    let all = samples::generate();
    let doc = read(all.iter().find(|s| s.name == "crlf.txt").unwrap()).unwrap();
    // 「The boats left early this morning.\nThe wind was cold…」是第 3–4 行
    let u = &doc.units[1];
    assert_eq!(u.loc, Loc::Lines { first: 3, last: 4 });
    let at = u.text.find("wind").unwrap();
    assert_eq!(u.locate(at..at + 4), Loc::Lines { first: 4, last: 4 });
    assert_eq!(u.locate(at..at + 4).label(), "第 4 行");
}

#[test]
fn forced_encoding() {
    let all = samples::generate();
    let big5 = all.iter().find(|s| s.name == "big5.txt").unwrap();
    let opts = Options {
        encoding: Some("big5".into()),
        ..Options::default()
    };
    let doc = engine_txt::from_bytes(&big5.bytes, Some("big5.txt"), &opts).unwrap();
    assert_eq!(doc.meta.encoding.unwrap().label(), "Big5（指定）");
    let bad = Options {
        encoding: Some("nope".into()),
        ..Options::default()
    };
    assert_eq!(
        engine_txt::from_bytes(&big5.bytes, Some("big5.txt"), &bad)
            .unwrap_err()
            .kind(),
        "bad_args"
    );
}

#[test]
fn open_reads_files_on_disk() {
    let dir = std::env::temp_dir().join(format!("engine-txt-open-{}", std::process::id()));
    samples::write_all(&dir).unwrap();
    let doc = engine_txt::open(dir.join("gbk.txt"), &Options::default()).unwrap();
    assert_eq!(doc.meta.encoding.unwrap().label(), "GBK（猜的）");
    assert_eq!(
        engine_txt::open(dir.join("missing.txt"), &Options::default())
            .unwrap_err()
            .to_string(),
        "找不到这个文件。"
    );
    assert_eq!(
        engine_txt::open(&dir, &Options::default())
            .unwrap_err()
            .kind(),
        "not_text"
    );
    let small = Options {
        max_bytes: 10,
        ..Options::default()
    };
    assert_eq!(
        engine_txt::open(dir.join("utf8.txt"), &small)
            .unwrap_err()
            .kind(),
        "too_large"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn json_shape_for_apps() {
    let all = samples::generate();
    let doc = read(all.iter().find(|s| s.name == "utf8.txt").unwrap()).unwrap();
    let v = serde_json::to_value(&doc).unwrap();
    assert_eq!(v["format"], "text");
    assert_eq!(
        v["meta"]["encoding"],
        serde_json::json!({ "name": "UTF-8", "by": "valid", "bom": false, "replaced": 0 })
    );
    assert_eq!(
        v["units"][0]["loc"],
        serde_json::json!({ "kind": "lines", "first": 1, "last": 1 })
    );
    assert_eq!(v["units"][0]["text"], "第一章　春天的河");
}

#[test]
fn other_engines_get_the_right_hint() {
    let all = samples::generate();
    let hint = |name: &str| {
        let s = all.iter().find(|s| s.name == name).unwrap();
        read(s).unwrap_err().hint()
    };
    assert_eq!(hint("page.html"), "用 web_extract 读。");
    assert_eq!(hint("sniff-html"), "用 web_extract 读。");
    assert_eq!(hint("table.csv"), "用 excel_read 读。");
    assert_eq!(hint("paper.pdf"), "用 pdf_read 读。");
    assert_eq!(hint("sniff-pdf"), "用 pdf_read 读。");
    assert_eq!(hint("report.docx"), "用 word_read 读。");
    assert_eq!(
        hint("photo.png"),
        "用 image_ocr 认图里的字，用 image_info 看图片信息。"
    );
    let error = |name: &str, bytes: &[u8]| {
        engine_txt::from_bytes(bytes, Some(name), &Options::default()).unwrap_err()
    };
    assert_eq!(error("deck.pptx", b"PK\x03\x04").hint(), "用 ppt_read 读。");
    let voice = error("recording", b"\0\0\0\x18ftypM4A \0\0\0\0M4A isom");
    assert_eq!(voice.kind(), "other_engine");
    assert_eq!(voice.to_string(), "这是录音文件，engine-txt 不读。");
    assert_eq!(
        voice.hint(),
        "用 audio_transcribe 转成文字，用 audio_info 看时长和音轨。"
    );
    let clip = error("clip.mov", b"");
    assert_eq!(clip.to_string(), "这是视频文件，engine-txt 不读。");
}

#[test]
fn rtf_elsewhere_or_broken() {
    let opts = Options::default();
    let err = engine_txt::from_bytes(b"{\\rtf1 not closed", Some("x.rtf"), &opts);
    if cfg!(target_os = "macos") {
        // textutil 对没关上的 RTF 也尽量读；真读不出来才报 damaged
        assert!(err.is_ok() || err.unwrap_err().kind() == "damaged");
        assert_eq!(
            engine_txt::from_bytes(b"plain words", Some("x.rtf"), &opts)
                .unwrap_err()
                .kind(),
            "damaged"
        );
    } else {
        assert_eq!(err.unwrap_err().to_string(), "RTF 只在 macOS 上能读。");
    }
}

#[test]
fn chapter_outlines_in_samples() {
    use engine_txt::testing::{DocumentExt, Span};
    use engine_txt::{OutlineItem, UnitKind};
    fn flat(items: &[OutlineItem], out: &mut Vec<(u8, String)>) {
        for i in items {
            out.push((i.level, i.title.clone()));
            flat(&i.children, out);
        }
    }
    let all = samples::generate();
    let get = |name: &str| read(all.iter().find(|s| s.name == name).unwrap()).unwrap();
    let zh = get("chapters.txt");
    assert!(zh.meta.outline_guessed);
    let mut got = vec![];
    flat(&zh.outline, &mut got);
    let want: Vec<(u8, String)> = [
        (1, "楔子"),
        (1, "卷一 春"),
        (2, "第一回 河水涨了 石桥上的人"),
        (2, "第二回 卖茶的老李 洗衣的阿婆"),
        (1, "卷二 夏"),
        (2, "第三回 北边来的风 南边去的船"),
    ]
    .into_iter()
    .map(|(l, t)| (l, t.to_string()))
    .collect();
    assert_eq!(got, want);
    // 书前目录、行首像标题的正文、紧挨着重复的前一个标题都还是正文
    let headings = zh
        .units
        .iter()
        .filter(|u| matches!(u.kind, UnitKind::Heading { .. }))
        .count();
    assert_eq!(headings, 6);
    assert!(
        zh.units
            .iter()
            .any(|u| u.text.ends_with("第三回中说的那条船，这里先不提。")
                && u.kind == UnitKind::Paragraph)
    );
    // 标题下面的分隔线单独一段，在那一回里
    let rule = zh
        .units
        .iter()
        .find(|u| u.text.starts_with("------"))
        .unwrap();
    assert_eq!(
        rule.loc,
        Loc::Section {
            path: vec!["卷一 春".into(), "第一回 河水涨了 石桥上的人".into()],
            paragraph: 1,
            first: 18,
            last: 18
        }
    );
    // 按章回号、目录序号、标题读，读到的是同一回
    for section in [
        "第3回",
        "第三回",
        "3.1",
        "第三回 北边来的风 南边去的船",
        "卷二 夏 › 第三回　北边来的风　南边去的船",
    ] {
        let e = zh.read(Some(&Span::section(section)), 2000).unwrap();
        assert!(
            e.text.starts_with("〔第 31 行〕\n第三回"),
            "{section}：{}",
            e.text
        );
        assert!(e.text.ends_with("船往南边去了。"), "{section}");
    }
    assert_eq!(
        zh.read(Some(&Span::section("第9回")), 2000)
            .unwrap_err()
            .kind(),
        "bad_range"
    );

    let en = get("chapters-en.txt");
    let mut got = vec![];
    flat(&en.outline, &mut got);
    let titles: Vec<&str> = got.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(
        titles,
        [
            "PART ONE",
            "CHAPTER I. The Boats",
            "CHAPTER II. The Wind",
            "PART TWO",
            "CHAPTER III. The Market",
            "Epilogue"
        ]
    );
    assert_eq!(
        got.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
        [1, 2, 2, 1, 2, 2]
    );
    let e = en.read(Some(&Span::section("chapter 2")), 2000).unwrap();
    assert!(e.text.contains("CHAPTER II. The Wind") && e.text.contains("sky was clear"));
    assert!(!e.text.contains("PART TWO"));

    // 只有一两个「第一章」的照旧没有目录，位置是行号
    for name in ["utf8.txt", "big5.txt", "novel.txt"] {
        let d = get(name);
        assert!(d.outline.is_empty() && !d.meta.outline_guessed, "{name}");
        assert!(
            d.units.iter().all(|u| matches!(u.loc, Loc::Lines { .. })),
            "{name}"
        );
    }
}

#[test]
fn stable_keys_in_samples() {
    use std::collections::HashSet;
    let all = samples::generate();
    // 每份读得出的样本，每个单元都有编号，一份之内不重
    for s in &all {
        let Ok(d) = read(s) else { continue };
        let keys: HashSet<&str> = d.units.iter().map(|u| u.key.as_str()).collect();
        assert_eq!(keys.len(), d.units.len(), "{} 的编号重了", s.name);
        assert!(d.units.iter().all(|u| u.key.len() >= 8), "{}", s.name);
    }
    let get = |name: &str| read(all.iter().find(|s| s.name == name).unwrap()).unwrap();
    let keys = |d: &engine_txt::Document| d.units.iter().map(|u| u.key.clone()).collect::<Vec<_>>();
    // 换编码、换行，编号一样
    let utf8 = get("utf8.txt");
    for name in ["gbk.txt", "utf16le-bom.txt", "utf16be.txt", "gb18030.txt"] {
        let d = get(name);
        if d.units.len() == utf8.units.len() {
            assert_eq!(keys(&d), keys(&utf8), "{name}");
        }
    }
    assert_eq!(keys(&get("crlf.txt")), keys(&get("cr.txt")));
    let lf =
        engine_txt::from_bytes(samples::EN.as_bytes(), Some("a.txt"), &Options::default()).unwrap();
    assert_eq!(keys(&get("crlf.txt")), keys(&lf));
    // 前面插一段、改一段，没动的段编号不变
    let text = samples::CHAPTERS_ZH;
    let edited = text
        .replace(
            "　　镇上的人都说，这条河比镇子老。",
            "　　新插的一段。\n\n　　镇上的人都说，这条河比镇子老。",
        )
        .replace("老李在桥头卖茶", "老李在桥头卖凉茶");
    let a = engine_txt::from_bytes(text.as_bytes(), Some("a.txt"), &Options::default()).unwrap();
    let b = engine_txt::from_bytes(edited.as_bytes(), Some("a.txt"), &Options::default()).unwrap();
    let kb: HashSet<&str> = b.units.iter().map(|u| u.key.as_str()).collect();
    let moved: Vec<&str> = a
        .units
        .iter()
        .filter(|u| !kb.contains(u.key.as_str()))
        .map(|u| u.text.as_str())
        .collect();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert!(moved[0].contains("卖茶"));
}
