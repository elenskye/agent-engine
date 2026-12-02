//! 生成样本本身：名字不重、能落盘、几份关键样本的字节对。

use std::collections::HashSet;

use engine_txt::samples::{self, Sample};

fn get(all: &[Sample], name: &str) -> Sample {
    all.iter()
        .find(|s| s.name == name)
        .cloned()
        .unwrap_or_else(|| panic!("没有样本 {name}"))
}

#[test]
fn names_are_unique_and_every_sample_expects_something() {
    let all = samples::generate();
    let mut seen = HashSet::new();
    for s in &all {
        assert!(seen.insert(s.name), "样本重名：{}", s.name);
        assert!(
            s.expect.format.is_some() || s.expect.error.is_some(),
            "{} 没写期望",
            s.name
        );
    }
    assert!(all.len() >= 40);
}

#[test]
fn writes_to_a_directory() {
    let dir = std::env::temp_dir().join(format!("engine-txt-samples-{}", std::process::id()));
    let paths = samples::write_all(&dir).unwrap();
    assert_eq!(paths.len(), samples::generate().len());
    for p in &paths {
        assert!(p.is_file());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn encoded_bytes_look_right() {
    let all = samples::generate();
    assert_eq!(&get(&all, "utf8-bom.txt").bytes[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(&get(&all, "utf16le-bom.txt").bytes[..2], &[0xFF, 0xFE]);
    assert_eq!(&get(&all, "utf16be-bom.txt").bytes[..2], &[0xFE, 0xFF]);
    // 「第」在 GBK 里是 B5DA，在 Big5 里是 B2C4，UTF-16LE 无 BOM 是 2C 7B。
    assert_eq!(&get(&all, "gbk.txt").bytes[..2], &[0xB5, 0xDA]);
    assert_eq!(&get(&all, "big5.txt").bytes[..2], &[0xB2, 0xC4]);
    assert_eq!(&get(&all, "utf16le.txt").bytes[..2], &[0x2C, 0x7B]);
    assert!(std::str::from_utf8(&get(&all, "gbk.txt").bytes).is_err());
    assert!(get(&all, "crlf.txt").bytes.windows(2).any(|w| w == b"\r\n"));
    let epub = get(&all, "sniff-epub").bytes;
    assert_eq!(&epub[30..38], b"mimetype");
    assert_eq!(&epub[38..58], b"application/epub+zip");
}
