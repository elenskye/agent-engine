//! 几个测试共用的 zip 小工具：读一个部件、列部件名、换掉一个部件或其中一段再打包（打包用 `samples::zipped`）。
use engine_excel::samples;
use std::io::{Cursor, Read};

/// 读一个部件的文字；没有这个部件交 `None`。
pub fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

/// 同 [`part`]，部件一定在。
pub fn part_text(bytes: &[u8], name: &str) -> String {
    part(bytes, name).unwrap()
}

/// 包里的部件名，照包里的先后。
pub fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    zip.file_names().map(|n| n.unwrap().into_owned()).collect()
}

/// 每个部件过一遍 `edit`（部件名、原字节），交回重新打的包。
fn repack(bytes: &[u8], mut edit: impl FnMut(&str, Vec<u8>) -> Vec<u8>) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        let b = edit(&n, b);
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

/// 部件 `name` 整个换成 `text`（包里没有就什么都不换）。
pub fn with_part(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    repack(bytes, |n, b| {
        if n == name {
            text.as_bytes().to_vec()
        } else {
            b
        }
    })
}

/// 部件 `name` 里第一处 `from` 换成 `to`（`from` 一定要在）。
pub fn swapped(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    repack(bytes, |n, b| {
        if n != name {
            return b;
        }
        let xml = String::from_utf8(b).unwrap();
        assert!(xml.contains(from), "{name} 里没有 {from}：{xml}");
        xml.replacen(from, to, 1).into_bytes()
    })
}

/// 去掉几个部件（内容类型、关系要自己另改）。
pub fn without_parts(bytes: &[u8], gone: &[&str]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let n = f.name().unwrap().to_string();
        if !gone.contains(&n.as_str()) {
            let mut b = vec![];
            f.read_to_end(&mut b).unwrap();
            parts.push((n, b));
        }
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}
