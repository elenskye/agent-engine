//! 旧格式只读文字。.doc、.rtf、.odt 由系统的 textutil 在测试时从一份 HTML 生成（macOS）；
//! Pages 要开 Pages，放在真实副本的核对里（`tests/real.rs`，`local/word/pages/`）。

use engine_word::Cancel;
use engine_word::legacy::{self, Text};
use engine_word::{Error, Format};

#[test]
fn docx_goes_through_the_engine() {
    let doc = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>你好</w:t></w:r></w:p></w:body></w:document>"#;
    let mut p = engine_word::package::Package::new();
    p.set("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#.to_vec());
    p.set("word/document.xml", doc.as_bytes().to_vec());
    let t = legacy::text(&p.write().unwrap(), &Cancel::new()).unwrap();
    assert_eq!(
        t,
        Text {
            format: Format::Docx,
            text: "你好\n".into()
        }
    );
}

#[test]
fn other_files_are_refused_by_kind() {
    assert_eq!(
        legacy::text(b"hello", &Cancel::new()).unwrap_err(),
        Error::NotDocx {
            found: Format::Unknown
        }
    );
    let mut locked = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    locked.resize(512, 0);
    locked.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(
        legacy::text(&locked, &Cancel::new()).unwrap_err(),
        Error::Locked
    );
    assert_eq!(
        legacy::pages_to_docx(b"hello", &Cancel::new()).unwrap_err(),
        Error::NotDocx {
            found: Format::Unknown
        }
    );
    let e = legacy::text_at(
        std::path::Path::new("/nonexistent/engine-word/x.doc"),
        &Cancel::new(),
    )
    .unwrap_err();
    assert_eq!(
        (e.kind(), e.to_string().as_str()),
        ("file", "读不了这个文件：不存在，或者没有权限")
    );
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use engine_word::sniff;
    use std::path::PathBuf;
    use std::process::Command;

    const HTML: &str = "<html><head><meta charset=\"utf-8\"></head><body><p>合成文稿：政治效能感是核心概念。</p><p>第二段 English 2026。</p><table><tr><td>甲</td><td>乙</td></tr></table></body></html>";

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// textutil 把 HTML 转成 .doc、.rtf、.odt（测试时生成，不进 Git）
    fn made(name: &str) -> (Dir, Vec<(Format, PathBuf)>) {
        let dir =
            Dir(std::env::temp_dir()
                .join(format!("engine-word-legacy-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let html = dir.0.join("in.html");
        std::fs::write(&html, HTML).unwrap();
        let mut out = Vec::new();
        for (f, ext) in [
            (Format::Doc, "doc"),
            (Format::Rtf, "rtf"),
            (Format::Odt, "odt"),
        ] {
            let p = dir.0.join(format!("sample.{ext}"));
            let ok = Command::new("/usr/bin/textutil")
                .args(["-convert", ext, "-output"])
                .arg(&p)
                .arg(&html)
                .status()
                .unwrap()
                .success();
            assert!(ok, "textutil 生成 {ext}");
            out.push((f, p));
        }
        (dir, out)
    }

    fn check(t: &Text) {
        assert!(
            t.text.contains("合成文稿：政治效能感是核心概念。"),
            "{:?}：{}",
            t.format,
            t.text
        );
        assert!(
            t.text.contains("第二段 English 2026。"),
            "{:?}：{}",
            t.format,
            t.text
        );
        assert!(
            t.text.contains('甲') && t.text.contains('乙'),
            "{:?}：{}",
            t.format,
            t.text
        );
    }

    #[test]
    fn doc_rtf_and_odt_read_through_textutil() {
        let (_dir, files) = made("bytes");
        for (f, p) in files {
            let bytes = std::fs::read(&p).unwrap();
            assert_eq!(sniff(&bytes), f);
            let t = legacy::text(&bytes, &Cancel::new()).unwrap();
            assert_eq!(t.format, f);
            check(&t);
            // 本机路径：直接读原文件，结果一样
            assert_eq!(legacy::text_at(&p, &Cancel::new()).unwrap(), t);
        }
    }

    /// 工具包也收旧格式：只有文字，一行一段，编号、分段、找照常
    #[test]
    fn tools_read_and_find_old_formats() {
        use engine_core::call::LocalHost;
        use serde_json::json;
        let (_dir, files) = made("tools");
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let ctx = host.ctx(&cancel);
        for (f, p) in files {
            let file = p.to_str().unwrap();
            let opened = legacy::open(&std::fs::read(&p).unwrap(), &cancel).unwrap();
            assert_eq!(opened.format(), f);
            assert!(opened.document().is_none());
            let out =
                engine_word::tools::call("word_read", &json!({ "file": file }), &ctx).unwrap();
            assert!(
                out.text
                    .starts_with(&format!("〔{}：只读得出文字", f.label())),
                "{}",
                out.text
            );
            assert!(
                out.text.contains("] 合成文稿：政治效能感是核心概念。"),
                "{}",
                out.text
            );
            assert_eq!(out.data["view"], "plain");
            let out = engine_word::tools::call(
                "word_find",
                &json!({ "file": file, "query": "政治效能感" }),
                &ctx,
            )
            .unwrap();
            assert_eq!(out.data["total"], 1, "{}", out.text);
            assert!(out.text.contains("- 第 1 段："), "{}", out.text);
            let out =
                engine_word::tools::call("word_outline", &json!({ "file": file }), &ctx).unwrap();
            assert!(out.text.contains("旧格式只读得出文字"), "{}", out.text);
        }
    }

    /// 坏了的 .doc、.odt：textutil 不报错，把整个文件当纯文字交回，引擎认出来报损坏
    #[test]
    fn broken_doc_and_odt_are_damaged() {
        let (_dir, files) = made("broken");
        for (f, p) in files.into_iter().filter(|(f, _)| *f != Format::Rtf) {
            let bytes = std::fs::read(&p).unwrap();
            for (how, broken) in [
                ("截掉一半", bytes[..bytes.len() / 2].to_vec()),
                (
                    "中间清零",
                    bytes
                        .iter()
                        .enumerate()
                        .map(|(i, b)| if (512..1536).contains(&i) { 0 } else { *b })
                        .collect(),
                ),
            ] {
                let e = match legacy::text(&broken, &Cancel::new()) {
                    Err(e) => e,
                    Ok(t) => panic!(
                        "{f:?} {how} 应该报错：{:?}",
                        t.text.chars().take(40).collect::<String>()
                    ),
                };
                // 坏得认不出格式时是「不是 Word」，不然是损坏
                assert!(
                    matches!(e.kind(), "damaged" | "not_docx"),
                    "{f:?} {how}：{e:?}"
                );
            }
        }
    }

    /// RTF 坏了不写输出，报损坏
    #[test]
    fn broken_rtf_is_damaged() {
        let e = legacy::text(b"{\\rtf1 ", &Cancel::new()).unwrap_err();
        assert_eq!(e.kind(), "damaged", "{e:?}");
        assert_eq!(e.to_string(), "文件损坏：.rtf 读不出来");
        assert!(e.detail().unwrap().contains("format"), "{:?}", e.detail());
    }
}
