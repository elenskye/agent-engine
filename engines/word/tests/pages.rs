//! 页图（`word_pages`，`docs/decisions.md`「借本机 Word 和 Pages」）：导出换成假的（`pages::Fake`，代码写的 PDF），不开 Word 也能测
//! 页码、超出、一次最多 5 页、缓存、快速查看、`max_side`、`format`、交给 Word 的副本。真 Word 的在 `tests/word_app.rs`。

#![cfg(all(feature = "samples", target_os = "macos"))]

use std::sync::atomic::Ordering;

use engine_core::Cancel;
use engine_word::package::Package;
use engine_word::pages::{self, Fake, PagesAsk, Via};
use engine_word::samples;

fn sample() -> Vec<u8> {
    samples::build().write().unwrap()
}

fn ask(pages: &str) -> PagesAsk {
    PagesAsk {
        pages: Some(pages.into()),
        ..PagesAsk::default()
    }
}

fn run(bytes: &[u8], ask: &PagesAsk, fake: &Fake) -> engine_word::Result<pages::Printed> {
    pages::pages(bytes, "样本", ask, fake, &Cancel::new())
}

/// 系统临时目录里的一个目录，用完删掉。
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!(
            "engine-word-pages-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn first_page_by_default_with_the_total() {
    let fake = Fake::word(3);
    let out = run(&sample(), &PagesAsk::default(), &fake).unwrap();
    assert_eq!(out.pages_total, Some(3));
    assert_eq!(out.pages, [1]);
    assert_eq!((out.via, out.cached), (Via::Word, false));
    let im = &out.images[0];
    assert_eq!((im.page, im.format), (1, "jpeg"));
    assert_eq!(im.attachment, "样本-1.jpg");
    assert!(im.bytes.starts_with(&[0xFF, 0xD8]), "JPEG");
    // A4 竖版：高是最长边
    assert_eq!(im.height, 1568);
    assert!(im.width < im.height);
    assert_eq!(fake.exports.load(Ordering::SeqCst), 1);
    let data = serde_json::to_value(&out).unwrap();
    assert_eq!(data["pages_total"], 3);
    assert_eq!(data["via"], "word");
    assert_eq!(data["images"][0]["attachment"], "样本-1.jpg");
    assert!(data.get("next").is_none());
}

#[test]
fn ranges_lists_and_open_ends() {
    let fake = Fake::word(4);
    let doc = sample();
    assert_eq!(run(&doc, &ask("2-4"), &fake).unwrap().pages, [2, 3, 4]);
    assert_eq!(run(&doc, &ask("1,3"), &fake).unwrap().pages, [1, 3]);
    assert_eq!(run(&doc, &ask("3-"), &fake).unwrap().pages, [3, 4]);
    // 结束页超出按最后一页算
    assert_eq!(run(&doc, &ask("2-9"), &fake).unwrap().pages, [2, 3, 4]);
}

#[test]
fn past_the_last_page_says_how_many() {
    let fake = Fake::word(3);
    let e = run(&sample(), &ask("9"), &fake).unwrap_err();
    assert_eq!(e.kind(), "bad_range");
    assert!(e.to_string().contains("没有第 9 页"), "{e}");
    assert!(e.to_string().contains("一共 3 页"), "{e}");
    // 写法不对的不借 Word
    let fake = Fake::word(3);
    for bad in ["二", "0", "3-2", ""] {
        let spec = if bad.is_empty() { "," } else { bad };
        let e = run(&sample(), &ask(spec), &fake).unwrap_err();
        assert_eq!(e.kind(), "bad_range", "{bad}");
    }
    assert_eq!(fake.exports.load(Ordering::SeqCst), 0);
}

#[test]
fn five_pages_at_most_then_next() {
    let fake = Fake::word(8);
    let out = run(&sample(), &ask("1-"), &fake).unwrap();
    assert_eq!(out.pages, [1, 2, 3, 4, 5]);
    assert_eq!(out.images.len(), 5);
    assert_eq!(out.next.as_ref().unwrap().pages, "6-8");
    let out = run(&sample(), &ask("1,2,3,4,6,8"), &fake).unwrap();
    assert_eq!(out.next.unwrap().pages, "8");
}

#[test]
fn max_side_and_png() {
    let fake = Fake::word(2);
    let out = run(
        &sample(),
        &PagesAsk {
            pages: Some("2".into()),
            max_side: 400,
            png: true,
        },
        &fake,
    )
    .unwrap();
    let im = &out.images[0];
    assert_eq!((im.format, im.height), ("png", 400));
    assert_eq!(im.attachment, "样本-2.png");
    assert!(im.bytes.starts_with(b"\x89PNG"));
}

#[test]
fn the_same_bytes_hit_the_cache() {
    let dir = Dir::new("cache");
    let fake = Fake {
        cache: Some(dir.0.clone()),
        ..Fake::word(3)
    };
    let doc = sample();
    let first = run(&doc, &ask("1"), &fake).unwrap();
    assert!(!first.cached);
    let file = dir.0.join(pages::cache_name(&doc));
    assert!(
        file.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("engine-word-pages-")
    );
    assert_eq!(
        file.file_name().unwrap().len(),
        "engine-word-pages-.pdf".len() + 16
    );
    assert!(file.is_file());
    // 放旧一点：命中时改成现在（clean.sh --round 只清一天没动的）
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86400);
    std::fs::File::options()
        .append(true)
        .open(&file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let second = run(&doc, &ask("2-3"), &fake).unwrap();
    assert!(second.cached);
    assert_eq!(second.pages, [2, 3]);
    assert_eq!(fake.exports.load(Ordering::SeqCst), 1, "命中缓存不借 Word");
    let touched = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert!(touched.elapsed().unwrap().as_secs() < 3600);
    // 别的字节：另借一次
    let other = samples::build_thesis_like().write().unwrap();
    assert!(!run(&other, &ask("1"), &fake).unwrap().cached);
    assert_eq!(fake.exports.load(Ordering::SeqCst), 2);
    // 缓存坏了：删掉重借
    std::fs::write(&file, b"not a pdf").unwrap();
    assert!(!run(&doc, &ask("1"), &fake).unwrap().cached);
    assert_eq!(fake.exports.load(Ordering::SeqCst), 3);
    assert!(std::fs::read(&file).unwrap().starts_with(b"%PDF"));
    // 缓存里有了，没装 Word 也照样出（用的是 Word 导出的）
    let no_word = Fake {
        cache: Some(dir.0.clone()),
        ..Fake::default()
    };
    let out = run(&doc, &ask("3"), &no_word).unwrap();
    assert_eq!(
        (out.via, out.cached, out.pages_total),
        (Via::Word, true, Some(3))
    );
}

#[test]
fn without_word_quicklook_gives_the_first_page_only() {
    let fake = Fake {
        quicklook: true,
        ..Fake::default()
    };
    let out = run(&sample(), &PagesAsk::default(), &fake).unwrap();
    assert_eq!(
        (out.via, out.pages_total, out.cached),
        (Via::Quicklook, None, false)
    );
    assert_eq!(out.pages, [1]);
    let im = &out.images[0];
    assert_eq!(im.attachment, "样本-1.jpg");
    assert!(im.bytes.starts_with(&[0xFF, 0xD8]), "转成 JPEG");
    assert!(im.width.max(im.height) <= 1568);
    let data = serde_json::to_value(&out).unwrap();
    assert_eq!(data["via"], "quicklook");
    assert!(data.get("pages_total").is_none());
    // png、max_side
    let out = run(
        &sample(),
        &PagesAsk {
            pages: None,
            max_side: 300,
            png: true,
        },
        &fake,
    )
    .unwrap();
    let im = &out.images[0];
    assert!(im.bytes.starts_with(b"\x89PNG"));
    assert_eq!(im.width.max(im.height), 300);
    // 第 2 页以后要 Word
    for spec in ["2", "1-2", "1-"] {
        let e = run(&sample(), &ask(spec), &fake).unwrap_err();
        assert_eq!(e.kind(), "app_missing", "{spec}");
        assert!(e.to_string().contains("第 2 页以后"), "{e}");
    }
    assert_eq!(fake.thumbnails.load(Ordering::SeqCst), 2);
    // 快速查看也不行
    let e = run(&sample(), &PagesAsk::default(), &Fake::default()).unwrap_err();
    assert_eq!(e.kind(), "app_missing");
}

/// .doc、.rtf、.odt 原样交给 Word（textutil 现生成）；加了密码的、不认的挡掉。
#[test]
fn old_formats_go_to_word_as_they_are() {
    let dir = Dir::new("formats");
    let html = dir.0.join("in.html");
    std::fs::write(&html, "<html><body><p>旧格式的一段。</p></body></html>").unwrap();
    for ext in ["doc", "rtf", "odt"] {
        let p = dir.0.join(format!("x.{ext}"));
        let ok = std::process::Command::new("/usr/bin/textutil")
            .args(["-convert", ext, "-output"])
            .arg(&p)
            .arg(&html)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(pages::prepared(&bytes).unwrap(), (ext, bytes.clone()));
        let fake = Fake::word(1);
        run(&bytes, &PagesAsk::default(), &fake).unwrap();
        assert_eq!(*fake.exts.lock().unwrap(), [ext]);
    }
    let locked = std::fs::read("tests/fixtures/locked-by-pages.docx").unwrap();
    assert_eq!(
        run(&locked, &PagesAsk::default(), &Fake::word(1))
            .unwrap_err()
            .kind(),
        "locked"
    );
    let e = run(b"plain text", &PagesAsk::default(), &Fake::word(1)).unwrap_err();
    assert_eq!(e.kind(), "not_docx");
}

/// 交给 Word 的副本：去掉「打开时更新域」，模板改成普通文档，带宏的存 .docm，别的部件逐字节一样。
#[test]
fn the_copy_for_word() {
    let mut pkg = samples::build();
    let settings = pkg.get_str("word/settings.xml").unwrap();
    let with = settings.replacen(
        "</w:settings>",
        r#"<w:updateFields w:val="true"/></w:settings>"#,
        1,
    );
    assert_ne!(with, settings);
    pkg.set("word/settings.xml", with.into_bytes());
    let doc = pkg.write().unwrap();
    let (ext, copy) = pages::prepared(&doc).unwrap();
    assert_eq!(ext, "docx");
    let (a, b) = (Package::read(&doc).unwrap(), Package::read(&copy).unwrap());
    assert_eq!(a.names(), b.names());
    for name in a.names() {
        if name == "word/settings.xml" {
            let s = b.get_str(name).unwrap();
            assert!(!s.contains("updateFields"));
            assert_eq!(s, settings);
        } else {
            assert_eq!(a.get(name), b.get(name), "{name} 不该动");
        }
    }
    // 交给假 Word 的是去掉了的
    let fake = Fake::word(1);
    run(&doc, &PagesAsk::default(), &fake).unwrap();

    // 没什么要改的：原样
    let plain = sample();
    assert_eq!(pages::prepared(&plain).unwrap().1, plain);

    // 模板、带宏的
    let retype = |from: &str, to: &str| {
        let mut p = samples::build();
        let t = p.get_str("[Content_Types].xml").unwrap().replace(from, to);
        p.set("[Content_Types].xml", t.into_bytes());
        p.write().unwrap()
    };
    let main = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    let dotx = "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
    let docm = "application/vnd.ms-word.document.macroEnabled.main+xml";
    let dotm = "application/vnd.ms-word.template.macroEnabledTemplate.main+xml";
    let (ext, copy) = pages::prepared(&retype(main, dotx)).unwrap();
    assert_eq!(ext, "docx");
    let types = Package::read(&copy)
        .unwrap()
        .get_str("[Content_Types].xml")
        .unwrap();
    assert!(types.contains(main) && !types.contains(dotx));
    assert_eq!(pages::prepared(&retype(main, docm)).unwrap().0, "docm");
    let (ext, copy) = pages::prepared(&retype(main, dotm)).unwrap();
    assert_eq!(ext, "docm");
    let types = Package::read(&copy)
        .unwrap()
        .get_str("[Content_Types].xml")
        .unwrap();
    assert!(types.contains(docm) && !types.contains(dotm));
}

#[test]
fn cancelled_before_word() {
    let fake = Fake::word(1);
    let cancel = Cancel::new();
    cancel.cancel();
    let e = pages::pages(&sample(), "x", &PagesAsk::default(), &fake, &cancel).unwrap_err();
    assert_eq!(e.kind(), "cancelled");
    assert_eq!(fake.exports.load(Ordering::SeqCst), 0);
}

/// 假的 PDF 页数对（经缓存那条路数，engine-word 不直接导出 engine-pdf）。
#[test]
fn fake_pdf_has_the_pages_asked_for() {
    let pdf = pages::fake_pdf(4);
    let doc = engine_pdf_pages(&pdf);
    assert_eq!(doc, 4);
}

fn engine_pdf_pages(pdf: &[u8]) -> u32 {
    // engine-word 不直接导出 engine-pdf：用「缓存」那条路数页（缓存里的 PDF 一共几页）
    let dir = Dir::new("count");
    let doc = sample();
    std::fs::write(dir.0.join(pages::cache_name(&doc)), pdf).unwrap();
    let fake = Fake {
        cache: Some(dir.0.clone()),
        ..Fake::default()
    };
    run(&doc, &PagesAsk::default(), &fake)
        .unwrap()
        .pages_total
        .unwrap()
}

/// 本机的快速查看（`qlmanage -t`，不开 Word）：装作没装 Word，走真的缩略图和转格式。手动跑：
///   cargo test --features samples --test pages quicklook_on_this_mac -- --ignored --nocapture
#[test]
#[ignore = "调系统的快速查看；手动跑"]
fn quicklook_on_this_mac() {
    use engine_word::pages::{Export, Local};
    struct NoWord;
    impl Export for NoWord {
        fn word(&self) -> bool {
            false
        }
        fn pdf(&self, ext: &str, copy: &[u8], cancel: &Cancel) -> engine_word::Result<Vec<u8>> {
            Local.pdf(ext, copy, cancel)
        }
        fn thumbnail(
            &self,
            ext: &str,
            bytes: &[u8],
            max_side: u32,
            cancel: &Cancel,
        ) -> engine_word::Result<Vec<u8>> {
            Local.thumbnail(ext, bytes, max_side, cancel)
        }
        fn cache_dir(&self) -> Option<std::path::PathBuf> {
            None
        }
    }
    let keep = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../local/tmp/word/word-check/pages");
    std::fs::create_dir_all(&keep).unwrap();
    for (png, side) in [(false, 1568), (true, 600)] {
        let start = std::time::Instant::now();
        let out = pages::pages(
            &samples::build_thesis_like().write().unwrap(),
            "quicklook",
            &PagesAsk {
                pages: None,
                max_side: side,
                png,
            },
            &NoWord,
            &Cancel::new(),
        )
        .unwrap();
        let im = &out.images[0];
        println!(
            "快速查看：{} {}×{}，{} 字节，{:.2} 秒",
            im.attachment,
            im.width,
            im.height,
            im.bytes.len(),
            start.elapsed().as_secs_f64()
        );
        assert_eq!(out.via, Via::Quicklook);
        assert!(im.width.max(im.height) <= side);
        assert!(im.bytes.len() > 2000);
        std::fs::write(keep.join(&im.attachment), &im.bytes).unwrap();
    }
}

#[test]
fn dirty_attributes_preserve_field_instructions() {
    let mut pkg = samples::build();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let field = r#"<w:fldSimple w:instr=" QUOTE &quot;文字 w:dirty='1'&quot; " w:dirty="true"><w:r><w:t>字</w:t></w:r></w:fldSimple>"#;
    let alias = r#"<w:fldSimple xmlns:alt="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:other="urn:other" alt:dirty='1' other:dirty='keep' w:instr=" QUOTE 1 "/>"#;
    let xml = xml.replacen("</w:p>", &format!("{field}{alias}</w:p>"), 1);
    pkg.set("word/document.xml", xml.into_bytes());
    let (_, bytes) = pages::prepared(&pkg.write().unwrap()).unwrap();
    let result = Package::read(&bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(result.contains(&field.replace(r#" w:dirty="true""#, "")));
    assert!(result.contains(&alias.replace(" alt:dirty='1'", "")));
}

#[test]
fn utf16_relationships_are_screened_in_original_encoding() {
    for endian in [None, Some(true), Some(false)] {
        let mut pkg = samples::build();
        let xml = r#"<?xml version="1.0" encoding="UTF-16"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="x/image" TargetMode="Extern&#97;l" Target="https://example.org/图.png"/></Relationships>"#;
        let encode = |s: &str| {
            let Some(little) = endian else {
                return s.replace("UTF-16", "UTF-8").into_bytes();
            };
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            bytes.extend(s.encode_utf16().flat_map(|u| {
                if little {
                    u.to_le_bytes()
                } else {
                    u.to_be_bytes()
                }
            }));
            bytes
        };
        let name = "word/_rels/header99.xml.rels";
        pkg.set(name, encode(xml));
        let (_, bytes) = pages::prepared(&pkg.write().unwrap()).unwrap();
        assert_eq!(
            Package::read(&bytes).unwrap().get(name).unwrap(),
            encode(&xml.replace("https://example.org/图.png", engine_core::office::NOWHERE))
        );
    }
}
