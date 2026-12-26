//! 包底层的旧行为：路径换算的反例，写出的整份字节（迁到 `engine_core::opc` 之前记的摘要，不许重新生成来消差异；
//! 升 `zip` 或压缩后端时除外）。
use super::*;
use std::io::{Cursor, Write as _};
use zip::write::{FullFileOptions, SimpleFileOptions};

/// 不规矩但读得了的包：目录条目、数据描述符、额外字段、Stored 和 Deflated 混着、有时间、类型清单不在最前。
fn odd(parts: &[(&str, &str)]) -> Vec<u8> {
    let time = zip::DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).unwrap();
    let mut zip = zip::ZipWriter::new_stream(Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default().last_modified_time(time);
    zip.add_directory("ppt/", plain).unwrap();
    for (i, (name, text)) in parts.iter().enumerate() {
        let mut options = FullFileOptions::default()
            .last_modified_time(time)
            .compression_method(
                [
                    zip::CompressionMethod::Stored,
                    zip::CompressionMethod::Deflated,
                ][i % 2],
            );
        if i % 3 == 0 {
            options.add_extra_field(0xbeef, *b"odd", false).unwrap();
        }
        zip.start_file(*name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner().into_inner()
}

fn digest(bytes: &[u8]) -> (usize, u64) {
    let hash = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
    (bytes.len(), bytes.iter().fold(0xcbf2_9ce4_8422_2325, hash))
}

fn sample() -> Package {
    let rel = |id, ty, target| {
        format!(r#"<Relationship Id="{id}" Type="http://x/{ty}" Target="{target}"/>"#)
    };
    let rels =
        |inner: String| format!(r#"<Relationships xmlns="{RELS_NS}">{inner}</Relationships>"#);
    let root = rels(rel("rId1", "officeDocument", "/PPT/./main.xml"));
    let main = rels(
        rel("rId1", "slide", "slides/slide1.xml")
            + &rel("rId2", "slide", "slides//slide2.xml#x")
            + &rel("rId3", "image", "../ppt/media/pic%20a.png")
            + &rel("rId4", "image", "../../ppt/media/lost.png"),
    );
    let bytes = odd(&[
        ("ppt/main.xml", "<main/>"),
        ("ppt/slides/slide1.xml", "<slide>一</slide>"),
        (
            TYPES,
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="a/xml"/><Default Extension="rels" ContentType="a/rels"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/main.xml" ContentType="a/main"/></Types>"#,
        ),
        ("_rels/.rels", &root),
        ("ppt/slides/slide2.xml", "<slide>二</slide>"),
        ("ppt/media/pic a.png", "png"),
        ("ppt/_rels/main.xml.rels", &main),
        ("ppt/media/lost.png", "lost"),
    ]);
    Package::open(bytes.into(), Limits::default()).unwrap()
}

#[test]
fn reaches_only_what_the_old_rules_reach() {
    let found: Vec<_> = sample().reachable().unwrap().into_iter().collect();
    // 越过包根的 rId4 不算指到东西
    assert_eq!(
        found,
        [
            "ppt/main.xml",
            "ppt/media/pic a.png",
            "ppt/slides/slide1.xml",
            "ppt/slides/slide2.xml"
        ]
    );
}

#[test]
fn written_bytes_stay_the_same() {
    let mut new = sample();
    new.put(
        "ppt/slides/slide3.xml",
        "a/xml",
        b"<slide>\xe4\xb8\x89</slide>".to_vec(),
    );
    let mut rels = new.rels("ppt/main.xml").unwrap();
    rels.retain(|r| r.id != "rId2");
    rels.push(Rel::to(
        "ppt/main.xml",
        "rId9".into(),
        "http://x/slide".into(),
        "ppt/slides/slide3.xml",
    ));
    new.set_rels("ppt/main.xml", rels);
    let made = new.finish(&Cancel::new()).unwrap();

    let mut kept = sample();
    kept.rewrite("ppt/slides/slide1.xml", b"<slide>1</slide>".to_vec());
    let mut rels = kept.rels("ppt/main.xml").unwrap();
    rels.retain(|r| r.id != "rId2");
    kept.set_rels("ppt/main.xml", rels);
    let (edited, changed) = kept.finish_kept(&Cancel::new()).unwrap();
    assert!(changed.contains("ppt/slides/slide2.xml"));
    assert_eq!(
        [digest(&made), digest(&edited)],
        [
            (1505, 12_328_693_003_408_846_829),
            (1520, 11_408_668_945_104_175_746)
        ]
    );
}
