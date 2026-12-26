//! OPC 包的底层：路径换算的反例、解压的上限、写包时原条目怎么留。
#![cfg(feature = "opc")]

use std::io::{Cursor, Read, Write};

use engine_core::opc::{
    AboveRoot::{Clamp, Reject},
    Error, Writer, decoded_name, dir_of, read, relative, rels_of, resolve,
};
use zip::write::{FullFileOptions, SimpleFileOptions};
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

type Zip = ZipArchive<Cursor<Vec<u8>>>;

fn open(bytes: &[u8]) -> Zip {
    ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap()
}

#[test]
fn targets() {
    for (owner, target, clamped, strict) in [
        ("", "xl/a.xml", "xl/a.xml", true),
        ("a/b.xml", "/x/./y", "x/y", true),
        ("a/b.xml", "../x", "x", true),
        ("a/b.xml", "../../x", "x", false),
        ("a/b.xml", "/../x", "x", false),
        ("a/b.xml", "c//d", "a/c/d", true),
        ("a/b.xml", "c%20d", "a/c%20d", true),
        ("a/b.xml", "x#p", "a/x#p", true),
        ("a/b.xml", "#p", "a/#p", true),
    ] {
        let base = dir_of(owner);
        assert_eq!(resolve(base, target, Clamp).as_deref(), Some(clamped));
        let want = strict.then_some(clamped);
        assert_eq!(resolve(base, target, Reject).as_deref(), want, "{target}");
    }
}

#[test]
fn relationship_files_and_relative_targets() {
    assert_eq!(rels_of(""), "_rels/.rels");
    assert_eq!(rels_of("a"), "_rels/a.rels");
    assert_eq!(rels_of("d/a"), "d/_rels/a.rels");
    for (owner, target, want) in [
        ("a.xml", "b.xml", "b.xml"),
        ("", "a/b.xml", "a/b.xml"),
        ("a/b.xml", "a/c/d.xml", "c/d.xml"),
        ("a/b/c.xml", "a/d.xml", "../d.xml"),
        ("a/b/c.xml", "a/b", "../b"),
        ("A/b.xml", "a/c.xml", "../a/c.xml"),
        ("中/甲.xml", "中/乙.xml", "乙.xml"),
    ] {
        assert_eq!(relative(owner, target), want, "{owner} {target}");
        assert_eq!(resolve(dir_of(owner), want, Reject).unwrap(), target);
    }
}

#[test]
fn escaped_names_decode_once_and_never_add_levels() {
    for (name, want) in [
        ("a/c%20d", Some("a/c d")),
        ("a/%E4%B8%AD.xml", Some("a/中.xml")),
        ("a/%2520", Some("a/%20")),
        ("a/b+c%20", Some("a/b+c ")),
        ("a/b", None),
        ("a%2Fb", None),
        ("a%5Cb", None),
        ("a/%2e%2e/b", None),
        ("a/%2E", None),
        ("a/%00", None),
        ("a/%GG", None),
        ("a/%2", None),
        ("a/%E4", None),
    ] {
        assert_eq!(decoded_name(name).as_deref(), want, "{name}");
    }
}

#[test]
fn oversized_parts_are_refused() {
    let data = [b'x'; 1000];
    let mut writer = Writer::new();
    writer.put("a", &data, None).unwrap();
    let mut bytes = writer.finish().unwrap();
    assert_eq!(read(&mut open(&bytes), 0, 1000).unwrap(), data);
    assert!(matches!(
        read(&mut open(&bytes), 0, 999),
        Err(Error::TooLarge)
    ));

    // 中央目录里的大小改小：声明的过得去，解压时也拦得住（这一版 zip 自己先报坏了）
    let at = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    bytes[at + 24..at + 28].copy_from_slice(&1u32.to_le_bytes());
    assert!(read(&mut open(&bytes), 0, 999).is_err());
}

#[test]
fn broken_data_is_not_too_large() {
    let mut writer = Writer::new();
    writer.put("a", &[b'x'; 100], None).unwrap();
    let mut bytes = writer.finish().unwrap();
    let at = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    bytes[at + 16] ^= 1; // CRC
    assert!(matches!(read(&mut open(&bytes), 0, 100), Err(Error::Io(_))));
}

/// 目录、Stored 和 Deflated、额外字段、时间、数据描述符、ZIP64 的头：都照原压缩字节拷过去。
#[test]
fn copies_keep_raw_entries() {
    let time = DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).unwrap();
    let mut source = ZipWriter::new_stream(Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default().last_modified_time(time);
    source.add_directory("d/", plain).unwrap();
    for (name, method, large) in [
        ("d/stored.png", CompressionMethod::Stored, false),
        ("[Content_Types].xml", CompressionMethod::Deflated, false),
        ("d/大.xml", CompressionMethod::Deflated, true),
    ] {
        let mut options = FullFileOptions::default()
            .last_modified_time(time)
            .compression_method(method)
            .large_file(large);
        options.add_extra_field(0xbeef, *b"odd", false).unwrap();
        source.start_file(name, options).unwrap();
        source.write_all(name.repeat(20).as_bytes()).unwrap();
    }
    let source = source.finish().unwrap().into_inner().into_inner();

    let entry = |zip: &mut Zip, i: usize| {
        let mut file = zip.by_index_raw(i).unwrap();
        let mut raw = vec![];
        file.read_to_end(&mut raw).unwrap();
        let name = file.name().unwrap().into_owned();
        let extra = file.extra_data().unwrap_or_default();
        let odd = extra.windows(3).any(|w| w == b"odd");
        let head = (file.compression(), file.crc32(), file.size());
        (name, head, file.last_modified(), odd, raw)
    };
    let (mut from, mut writer) = (open(&source), Writer::new());
    writer.put("first.xml", b"<a/>", None).unwrap();
    for i in 0..from.len() {
        writer.copy(from.by_index_raw(i).unwrap()).unwrap();
    }
    writer
        .copy_as(from.by_index_raw(3).unwrap(), "d/副本.xml")
        .unwrap();
    let mut made = open(&writer.finish().unwrap());
    assert_eq!(made.len(), 6);
    for i in 0..from.len() {
        assert_eq!(entry(&mut made, i + 1), entry(&mut from, i));
    }
    let (copy, original) = (entry(&mut made, 5), entry(&mut from, 3));
    assert_eq!(copy.0, "d/副本.xml");
    assert_eq!((copy.1, copy.4), (original.1, original.4));
    let new = entry(&mut made, 0);
    assert_eq!(
        (new.1.0, new.2),
        (CompressionMethod::Deflated, Some(DateTime::default()))
    );
}
