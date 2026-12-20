use engine_ppt::{Document, Error, Limits, OldFormat, Open};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
    time::Instant,
};

fn zip<T: AsRef<[u8]>>(parts: &[(&str, T)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, body) in parts {
        zip.start_file(
            *name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(body.as_ref()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/></Types>"#;
const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#;
fn main_xml(xml: &str) -> Vec<u8> {
    zip(&[
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", RELS),
        ("ppt/presentation.xml", xml),
    ])
}
#[test]
fn bad_inputs() {
    let open = |bytes: Vec<u8>| Document::open(bytes, &Open::default()).err().unwrap();
    assert_eq!(open(vec![]), Error::NotPptx);
    assert!(matches!(open(b"PK\x03\x04".to_vec()), Error::Damaged(_)));
    // 只有 OLE 签名和流名的残缺文件，不能当作真正的复合文档。
    for name in ["EncryptedPackage", "PowerPoint Document"] {
        let mut bytes = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        bytes.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        assert!(matches!(open(bytes), Error::Damaged(_)));
    }
    assert_eq!(
        open(zip(&[("Index/Document.iwa", "x")])),
        Error::OldFormat(OldFormat::Keynote)
    );
    assert_eq!(open(zip(&[("word/document.xml", "x")])), Error::NotPptx);
    assert!(matches!(
        open(zip(&[
            ("[Content_Types].xml", TYPES),
            ("_rels/.rels", RELS)
        ])),
        Error::Damaged(_)
    ));
    assert!(matches!(
        open(main_xml(
            "<!DOCTYPE p:presentation [<!ENTITY x 'x'>]><p:presentation xmlns:p='http://schemas.openxmlformats.org/presentationml/2006/main'/>"
        )),
        Error::Damaged(_)
    ));
    let deep = format!(
        "<p:presentation xmlns:p='http://schemas.openxmlformats.org/presentationml/2006/main'>{}{}</p:presentation>",
        "<x>".repeat(300),
        "</x>".repeat(300)
    );
    assert!(matches!(open(main_xml(&deep)), Error::Damaged(_)));
    assert!(matches!(
        open(zip(&[("A", "x"), ("a", "y")])),
        Error::Damaged(_)
    ));
}
#[test]
fn strict_and_limits() {
    let bytes =
        main_xml("<x:presentation xmlns:x='http://purl.oclc.org/ooxml/presentationml/main'/>");
    let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
    assert!(doc.deck().strict);
    assert_eq!(doc.fingerprint_source().len(), 64);
    let limits = Limits {
        part: 8,
        ..Limits::default()
    };
    assert_eq!(
        Document::open(
            bytes.clone(),
            &Open {
                limits,
                ..Open::default()
            }
        )
        .err(),
        Some(Error::TooLarge)
    );
    let cancel = engine_core::Cancel::new();
    cancel.cancel();
    assert_eq!(
        Document::open(
            bytes,
            &Open {
                cancel: Some(cancel),
                ..Open::default()
            }
        )
        .err(),
        Some(Error::Cancelled)
    );
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Document>();
}
#[test]
fn utf16_and_zip_limits() {
    let xml = "<?xml version='1.0' encoding='UTF-16'?><presentation xmlns='http://schemas.openxmlformats.org/presentationml/2006/main'/>";
    for little in [true, false] {
        let mut bytes = if little {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        bytes.extend(xml.encode_utf16().flat_map(|u| {
            if little {
                u.to_le_bytes()
            } else {
                u.to_be_bytes()
            }
        }));
        let archive = zip(&[
            ("[Content_Types].xml", TYPES.as_bytes()),
            ("_rels/.rels", RELS.as_bytes()),
            ("ppt/presentation.xml", &bytes),
        ]);
        assert!(Document::open(archive, &Open::default()).is_ok());
    }
    let large = format!(
        "<p:presentation xmlns:p='http://schemas.openxmlformats.org/presentationml/2006/main'><p:ext>{}</p:ext></p:presentation>",
        "x".repeat(1024 * 1024)
    );
    let archive = main_xml(&large);
    assert!(archive.len() < 4096);
    let limits = Limits {
        part: 4096,
        ..Limits::default()
    };
    assert_eq!(
        Document::open(
            archive.clone(),
            &Open {
                limits,
                ..Open::default()
            }
        )
        .unwrap_err(),
        Error::TooLarge
    );
    // 篡改中央目录和本地头的声明大小，仍按真实解压数据卡上限。
    let mut forged = archive;
    let mut signatures = vec![];
    for (i, w) in forged.windows(4).enumerate() {
        if w == b"PK\x01\x02" {
            signatures.push((i + 24, i + 46));
        } else if w == b"PK\x03\x04" {
            signatures.push((i + 22, i + 30));
        }
    }
    for (size, name) in signatures {
        if forged
            .get(name..)
            .is_some_and(|b| b.starts_with(b"ppt/presentation.xml"))
        {
            forged[size..size + 4].copy_from_slice(&1u32.to_le_bytes());
        }
    }
    assert!(matches!(
        Document::open(
            forged,
            &Open {
                limits,
                ..Open::default()
            }
        ),
        Err(Error::TooLarge | Error::Damaged(_))
    ));
    // 大小写重名之外，也检查 ZIP 目录中完全相同的名字。
    let mut duplicate = zip(&[("entryA", "x"), ("entryB", "y")]);
    let positions: Vec<_> = duplicate
        .windows(6)
        .enumerate()
        .filter(|(_, w)| *w == b"entryB")
        .map(|(i, _)| i + 5)
        .collect();
    for i in positions {
        duplicate[i] = b'A';
    }
    assert!(matches!(
        Document::open(duplicate, &Open::default()),
        Err(Error::Damaged(_))
    ));
    for (encrypted, expected) in [
        (true, Error::Locked),
        (false, Error::UnsupportedCompression),
    ] {
        let mut archive = main_xml(
            "<presentation xmlns='http://schemas.openxmlformats.org/presentationml/2006/main'/>",
        );
        let positions: Vec<_> = archive
            .windows(4)
            .enumerate()
            .filter_map(|(i, w)| match w {
                b"PK\x03\x04"
                    if archive
                        .get(i + 30..)
                        .is_some_and(|b| b.starts_with(b"[Content_Types].xml")) =>
                {
                    Some((i + 6, i + 8))
                }
                b"PK\x01\x02"
                    if archive
                        .get(i + 46..)
                        .is_some_and(|b| b.starts_with(b"[Content_Types].xml")) =>
                {
                    Some((i + 8, i + 10))
                }
                _ => None,
            })
            .collect();
        for (flags, method) in positions {
            if encrypted {
                archive[flags] |= 1;
            } else {
                archive[method..method + 2].copy_from_slice(&98u16.to_le_bytes());
            }
        }
        assert_eq!(
            Document::open(archive, &Open::default()).unwrap_err(),
            expected
        );
    }
}
#[test]
fn formats_and_media() {
    use engine_ppt::Format;
    for (kind, ty) in [
        (
            Format::Pptx,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        ),
        (
            Format::Pptm,
            "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
        ),
        (
            Format::Potx,
            "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
        ),
        (
            Format::Potm,
            "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
        ),
        (
            Format::Ppsx,
            "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
        ),
        (
            Format::Ppsm,
            "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml",
        ),
    ] {
        let types = TYPES.replace(
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
            ty,
        );
        let bytes = zip(&[
            ("[CONTENT_TYPES].XML", types.as_str()),
            ("_RELS/.RELS", RELS),
            (
                "PPT/PRESENTATION.XML",
                "<presentation xmlns='http://schemas.openxmlformats.org/presentationml/2006/main'/>",
            ),
            ("ppt/media/item.png", "image"),
        ]);
        let doc = Document::open(
            bytes.clone(),
            &Open {
                name: Some("example.docx".into()),
                ..Open::default()
            },
        )
        .unwrap();
        assert_eq!(doc.format(), kind);
        assert_eq!(doc.media("PPT/MEDIA/ITEM.PNG").unwrap(), b"image");
        let limits = Limits {
            media: 4,
            ..Limits::default()
        };
        let doc = Document::open(
            bytes.clone(),
            &Open {
                limits,
                ..Open::default()
            },
        )
        .unwrap();
        assert_eq!(
            doc.media("ppt/media/item.png").unwrap_err(),
            Error::TooLarge
        );
        let limits = Limits {
            entries: 2,
            ..Limits::default()
        };
        assert_eq!(
            Document::open(
                bytes,
                &Open {
                    limits,
                    ..Open::default()
                }
            )
            .unwrap_err(),
            Error::TooLarge
        );
    }
}
#[test]
#[ignore]
fn local_samples() {
    fn walk(dir: &Path, failures: &mut usize) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, failures);
            } else if path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                matches!(s.to_ascii_lowercase().as_str(), "pptx" | "pptm" | "potx")
            }) {
                let now = Instant::now();
                match Document::open(fs::read(&path).unwrap(), &Open::default()) {
                    Ok(d) => {
                        if path
                            .file_name()
                            .is_some_and(|n| n == "modern-comments.pptx")
                        {
                            assert!(d.deck().pages.iter().flat_map(|p| &p.comments).any(
                                |c| matches!(c.anchor, engine_ppt::model::Anchor::Text { .. })
                            ));
                            assert!(!d.deck().pages.iter().flat_map(|p| &p.comments).any(
                                |c| matches!(
                                    c.anchor,
                                    engine_ppt::model::Anchor::Lost(_)
                                        | engine_ppt::model::Anchor::Gone
                                )
                            ));
                        }
                        println!(
                            "{}: {} 页，{} 元素，{} 批注，{} 警告，{} ms",
                            path.file_name().unwrap().to_string_lossy(),
                            d.deck().pages.len(),
                            d.deck()
                                .pages
                                .iter()
                                .map(|p| p.walk().count())
                                .sum::<usize>(),
                            d.deck()
                                .pages
                                .iter()
                                .map(|p| p.comments.len())
                                .sum::<usize>(),
                            d.deck().warnings.len(),
                            now.elapsed().as_millis()
                        );
                        for w in &d.deck().warnings {
                            println!("  {w}");
                        }
                        for e in d.deck().pages.iter().flat_map(|p| p.walk()) {
                            match &e.kind {
                                engine_ppt::model::Kind::Chart(c) => println!(
                                    "  图表 {} 系列，{} 类别",
                                    c.series.len(),
                                    c.categories.len()
                                ),
                                engine_ppt::model::Kind::SmartArt(s) => {
                                    println!("  SmartArt {} 文字节点", s.len())
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(e) => {
                        *failures += 1;
                        println!("{}: {e}", path.file_name().unwrap().to_string_lossy());
                    }
                }
            }
        }
    }
    let dir = std::env::var("ENGINE_PPT_SAMPLES").unwrap_or_else(|_| "../../local/ppt".into());
    let mut failures = 0;
    walk(Path::new(&dir), &mut failures);
    assert_eq!(failures, 0);
}

#[test]
fn invalid_slide_size() {
    for (cx, cy) in [("-1", "100"), ("100", "0"), ("x", "100")] {
        let xml = format!(
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldSz cx="{cx}" cy="{cy}"/></p:presentation>"#
        );
        assert!(matches!(
            Document::open(main_xml(&xml), &Open::default()),
            Err(Error::Damaged(_))
        ));
    }
}

#[test]
fn f2_ole_names_only_in_directory() {
    // CFB：一个 FAT 扇区、一个目录扇区、一个正文扇区。
    let mut bytes = vec![0u8; 4 * 512];
    bytes[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    bytes[30..32].copy_from_slice(&9u16.to_le_bytes());
    let put = |b: &mut [u8], at: usize, n: u32| b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    for (at, n) in [(44, 1), (48, 1), (68, 0xffff_fffe), (76, 0)] {
        put(&mut bytes, at, n);
    }
    bytes[80..512].fill(0xff);
    bytes[512..1024].fill(0xff);
    for (i, n) in [0xffff_fffd, 0xffff_fffe, 0xffff_fffe]
        .into_iter()
        .enumerate()
    {
        put(&mut bytes, 512 + i * 4, n);
    }
    let entry = |b: &mut [u8], i: usize, name: &str, kind: u8| {
        let e = &mut b[1024 + i * 128..1024 + (i + 1) * 128];
        let units: Vec<_> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        e[..units.len()].copy_from_slice(&units);
        e[64..66].copy_from_slice(&(units.len() as u16).to_le_bytes());
        e[66] = kind;
    };
    entry(&mut bytes, 0, "Root Entry", 5);
    entry(&mut bytes, 1, "PowerPoint Document", 2);
    let needle: Vec<_> = "EncryptedPackage"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    bytes[1536..1536 + needle.len()].copy_from_slice(&needle);
    assert_eq!(
        Document::open(bytes.clone(), &Open::default()).unwrap_err(),
        Error::OldFormat(OldFormat::Ppt)
    );
    entry(&mut bytes, 2, "EncryptedPackage", 1);
    assert_eq!(
        Document::open(bytes.clone(), &Open::default()).unwrap_err(),
        Error::OldFormat(OldFormat::Ppt)
    );
    entry(&mut bytes, 2, "EncryptedPackage", 2);
    assert_eq!(
        Document::open(bytes, &Open::default()).unwrap_err(),
        Error::Locked
    );
}
