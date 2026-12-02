//! 给一本没有纸书页码的 EPUB 造一份带页码表的副本，核对 `pages` 用（v0.3 Phase 6；站主手头没有带页码的中文书）。
//!
//! ```bash
//! cargo run --example paged_epub -- local/epub/动物农场.epub "local/epub/动物农场（加了页码表）.epub" ncx
//! ```
//!
//! - 在正文里挑 16 个段落（照书脊的顺序、隔得差不多远），插一个空的锚点 `<span id="engine-txt-page-N"/>`：
//!   单数页插在段首，双数页插在段中间（可见的字数的一半处），这样两头都有段中间换页的情况。
//! - 页码表照标准写法塞进目录文件：`ncx` 是 `toc.ncx` 里的 `<pageList>`；`nav` 是 EPUB 3 的
//!   `<nav epub:type="page-list">`，书里没有 nav 文件就加一份只有页码表的（目录照旧从 ncx 来）。
//! - 页码从第 21 页起（像正文前有几页前言），别的文件原样照搬。读 Apple Books 存成文件夹的书也行。
//!
//! 只拿来造测试用的副本，放 `local/`，不进 Git。

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const PAGES: usize = 16;
const FIRST: usize = 21;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, kind] = &args[..] else {
        eprintln!("用法：paged_epub <书.epub 或文件夹> <新的.epub> <ncx|nav>");
        std::process::exit(2);
    };
    let mut files = read_all(Path::new(input));
    let opf_path = attr_of(
        first_tag(text(&files, "META-INF/container.xml"), "rootfile").unwrap(),
        "full-path",
    )
    .unwrap();
    let opf = text(&files, &opf_path).to_string();
    let base = dir_of(&opf_path);
    // 清单：id → (路径, media-type, properties)
    let mut manifest = BTreeMap::new();
    for tag in tags(&opf, "item") {
        if let (Some(id), Some(href)) = (attr_of(tag, "id"), attr_of(tag, "href")) {
            manifest.insert(
                id,
                (
                    join(&base, &href),
                    attr_of(tag, "media-type").unwrap_or_default(),
                    attr_of(tag, "properties").unwrap_or_default(),
                ),
            );
        }
    }
    let spine: Vec<String> = tags(&opf, "itemref")
        .into_iter()
        .filter(|t| attr_of(t, "linear").as_deref() != Some("no"))
        .filter_map(|t| attr_of(t, "idref"))
        .filter_map(|id| manifest.get(&id))
        .filter(|(_, m, _)| m.contains("html"))
        .map(|(p, _, _)| p.clone())
        .collect();

    // 候选的段落：（正文，段首标签结束处，段尾 `</p>` 处），可见的字至少 40 个
    let mut candidates = vec![];
    for doc in &spine {
        let html = text(&files, doc);
        let mut at = 0;
        while let Some(i) = html[at..].find("<p").map(|i| at + i) {
            at = i + 2;
            if !html[at..].starts_with(['>', ' ', '\n', '\t', '\r']) {
                continue;
            }
            let Some(open_end) = html[i..].find('>').map(|j| i + j + 1) else {
                break;
            };
            let Some(close) = html[open_end..].find("</p>").map(|j| open_end + j) else {
                break;
            };
            if visible(&html[open_end..close]) >= 40 {
                candidates.push((doc.clone(), open_end, close));
            }
            at = close;
        }
    }
    assert!(candidates.len() > PAGES * 2, "段落太少");
    // 隔得差不多远地挑，前面 5% 跳过（版权页、目录）
    let skip = candidates.len() / 20;
    let step = (candidates.len() - skip) / PAGES;
    let mut picks: Vec<(String, usize, usize)> = (0..PAGES)
        .map(|k| {
            let (doc, open_end, close) = &candidates[skip + k * step];
            let page = FIRST + k;
            let at = if page % 2 == 1 {
                *open_end
            } else {
                middle(text(&files, doc), *open_end, *close)
            };
            (doc.clone(), at, page)
        })
        .collect();
    // 从后往前插，前面的位置不变
    picks.sort_by(|a, b| (&a.0, b.1).cmp(&(&b.0, a.1)));
    for (doc, at, page) in &picks {
        let html = files.get_mut(doc).unwrap();
        let mut s = String::from_utf8(std::mem::take(html)).unwrap();
        s.insert_str(*at, &format!("<span id=\"engine-txt-page-{page}\"></span>"));
        *html = s.into_bytes();
    }
    picks.sort_by_key(|p| p.2);

    match kind.as_str() {
        "ncx" => {
            let ncx = manifest
                .values()
                .find(|(_, m, _)| m == "application/x-dtbncx+xml")
                .map(|(p, _, _)| p.clone())
                .expect("没有 ncx");
            let mut s = text(&files, &ncx).to_string();
            let mut list = String::from("<pageList>\n<navLabel><text>页码</text></navLabel>\n");
            for (doc, _, page) in &picks {
                list += &format!(
                    "<pageTarget id=\"page-{page}\" type=\"normal\" value=\"{page}\"><navLabel><text>{page}</text></navLabel><content src=\"{}#engine-txt-page-{page}\"/></pageTarget>\n",
                    relative(&dir_of(&ncx), doc)
                );
            }
            list += "</pageList>\n";
            let end = s.rfind("</ncx>").expect("ncx 没关上");
            s.insert_str(end, &list);
            files.insert(ncx, s.into_bytes());
        }
        "nav" => {
            let nav = manifest
                .values()
                .find(|(_, _, p)| p.split_whitespace().any(|x| x == "nav"))
                .map(|(p, _, _)| p.clone());
            let nav_path = nav
                .clone()
                .unwrap_or_else(|| join(&base, "engine-txt-pages.xhtml"));
            let mut items = String::new();
            for (doc, _, page) in &picks {
                items += &format!(
                    "<li><a href=\"{}#engine-txt-page-{page}\">{page}</a></li>\n",
                    relative(&dir_of(&nav_path), doc)
                );
            }
            let block = format!(
                "<nav epub:type=\"page-list\" hidden=\"\"><h2>页码</h2><ol>\n{items}</ol></nav>\n"
            );
            match nav {
                Some(p) => {
                    let mut s = text(&files, &p).to_string();
                    let end = s.rfind("</body>").expect("nav 没有 body");
                    s.insert_str(end, &block);
                    files.insert(p, s.into_bytes());
                }
                None => {
                    let page = format!(
                        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>页码</title></head>\n<body>\n{block}</body>\n</html>\n"
                    );
                    files.insert(nav_path.clone(), page.into_bytes());
                    let href = relative(&base, &nav_path);
                    let item = format!(
                        "<item href=\"{href}\" id=\"engine-txt-pages\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n"
                    );
                    let mut s = opf.clone();
                    let end = s.find("</manifest>").expect("没有 manifest");
                    s.insert_str(end, &item);
                    files.insert(opf_path.clone(), s.into_bytes());
                }
            }
        }
        _ => panic!("ncx 还是 nav？"),
    }
    write_all(&files, Path::new(output));
    for (doc, _, page) in &picks {
        println!("第 {page} 页：{doc}");
    }
    println!("写好了：{output}");
}

/// 压缩包或文件夹里的全部文件：容器里的路径 → 字节。
fn read_all(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if path.is_dir() {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    let rel = p
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(rel, std::fs::read(&p).unwrap());
                }
            }
        }
        walk(path, path, &mut out);
        return out;
    }
    let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .collect();
    for name in names {
        if name.ends_with('/') {
            continue;
        }
        let mut buf = vec![];
        zip.by_name(&name).unwrap().read_to_end(&mut buf).unwrap();
        out.insert(name, buf);
    }
    out
}

fn write_all(files: &BTreeMap<String, Vec<u8>>, path: &Path) {
    let mut w = ZipWriter::new(std::fs::File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    w.start_file("mimetype", stored).unwrap();
    w.write_all(b"application/epub+zip").unwrap();
    for (name, bytes) in files {
        if name == "mimetype" || name.starts_with('.') || name.contains("/.") {
            continue;
        }
        w.start_file(name.as_str(), deflated).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap();
}

fn text<'a>(files: &'a BTreeMap<String, Vec<u8>>, name: &str) -> &'a str {
    std::str::from_utf8(files.get(name).unwrap_or_else(|| panic!("没有 {name}"))).unwrap()
}

/// `<name …>` 这样的开始标签（不含 `<`、`>`）。
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = vec![];
    let open = format!("<{name}");
    let mut at = 0;
    while let Some(i) = xml[at..].find(&open).map(|i| at + i) {
        at = i + open.len();
        if !xml[at..].starts_with([' ', '\n', '\t', '\r', '/', '>']) {
            continue;
        }
        let end = xml[at..].find('>').map_or(xml.len(), |j| at + j);
        out.push(&xml[i + 1..end]);
        at = end;
    }
    out
}

fn first_tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    tags(xml, name).into_iter().next()
}

fn attr_of(tag: &str, name: &str) -> Option<String> {
    let mut at = 0;
    while let Some(i) = tag[at..].find(name).map(|i| at + i) {
        at = i + name.len();
        let before_ok = i == 0 || tag[..i].ends_with([' ', '\n', '\t', '\r']);
        let rest = tag[at..].trim_start();
        if before_ok && let Some(rest) = rest.strip_prefix('=') {
            let rest = rest.trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                let v = &rest[1..];
                return v.find(q).map(|j| v[..j].to_string());
            }
        }
    }
    None
}

fn dir_of(path: &str) -> String {
    path.rsplit_once('/')
        .map_or(String::new(), |(d, _)| d.to_string())
}

fn join(dir: &str, href: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() {
        vec![]
    } else {
        dir.split('/').collect()
    };
    for seg in href.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// 从 `dir` 指到 `path` 的相对路径。
fn relative(dir: &str, path: &str) -> String {
    let from: Vec<&str> = if dir.is_empty() {
        vec![]
    } else {
        dir.split('/').collect()
    };
    let to: Vec<&str> = path.split('/').collect();
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; from.len() - same];
    out.extend(&to[same..]);
    PathBuf::from_iter(out).to_string_lossy().replace('\\', "/")
}

/// 标签、实体以外的字有几个（不算空白）。
fn visible(html: &str) -> usize {
    let (mut n, mut tag, mut ent) = (0, false, false);
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            '&' if !tag => ent = true,
            ';' if ent => {
                ent = false;
                n += 1;
            }
            _ if tag || ent => {}
            c if c.is_whitespace() => {}
            _ => n += 1,
        }
    }
    n
}

/// 段里可见的字一半处的字节位置（不在标签、实体中间）。
fn middle(html: &str, start: usize, end: usize) -> usize {
    let half = visible(&html[start..end]) / 2;
    let (mut n, mut tag, mut ent) = (0, false, false);
    for (i, c) in html[start..end].char_indices() {
        if n >= half && !tag && !ent {
            return start + i;
        }
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            '&' if !tag => ent = true,
            ';' if ent => {
                ent = false;
                n += 1;
            }
            _ if tag || ent => {}
            c if c.is_whitespace() => {}
            _ => n += 1,
        }
    }
    end
}
