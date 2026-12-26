//! EPUB（`docs/design.md` §3.3）：压缩包（或 Apple Books 存成的文件夹）→ `META-INF/container.xml` → OPF（元数据、清单、书脊）
//! → 目录（EPUB 3 nav / EPUB 2 ncx）→ 页码表（page-list / ncx pageList / `page-map.xml` / 正文里的分页锚点）→ 每份正文的块 → 单元。
//!
//! 读法从 Pith concept-engine 的 `epub.rs` 搬来，块和 Pith 的一一对应（逐字对照过）。和 Pith 不一样的地方
//! （`docs/decisions.md`「EPUB」记着）：
//! - 位置按字节（Pith 按字）；
//! - `pre` 里的空白和换行照留（Pith 合并成一个空格）；
//! - 正文加了密报 `drm`；解压有上限（`ENTRY_MAX`、`Options::max_bytes`），超了报 `too_large`；逐份正文查取消；
//! - 读得了 Apple Books 存成文件夹的 EPUB；文件名大小写对不上时再不分大小写找一次；目录指到拆分前的文件名时照页码表的办法对上；
//! - 正文不是 UTF-8 时照文件里声明的编码解（Pith 换成替换符）；书的标识先取 `unique-identifier` 指的那一个。
//!
//! 哪块是正文、旁注、注释、导读，段落号怎么编，归 App（Pith 的 `text`）；这里只交出块、HTML 线索、id、注释引用和分页点。

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use encoding_rs::Encoding as Enc;

use crate::markup::{self, Element, Node};
use crate::{
    Anchor, Document, Error, Format, HtmlHints, ImageRef, Loc, Meta, NoteRef, Options, OutlineItem,
    PageBreak, PageSource, Unit, UnitKind,
};

/// 压缩包里一个文件解压后最多多大（防压缩炸弹；真书的一份正文很少过 5 MB）。
pub const ENTRY_MAX: u64 = 64 * 1024 * 1024;
/// 文件夹形式的 EPUB 最多看多少个文件。
const FOLDER_FILES_MAX: usize = 100_000;

/// 只混淆了字体、不算版权保护的加密方式。
const FONT_OBFUSCATION: &[&str] = &[
    "http://www.idpf.org/2008/embedding",
    "http://ns.adobe.com/pdf/enc#RC",
];

/// 读内存里的 EPUB（压缩包）。
pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    opts.cancel.check()?;
    let z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| Error::Damaged)?;
    let names = z
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .collect();
    let book = Reader::new(Zipped { z }, names, opts).book()?;
    Ok(document(book, bytes.len() as u64))
}

/// 取 EPUB 里的一个文件（图片这类）：`name` 是压缩包里的完整路径（[`crate::ImageRef::src`]），大小写对不上时不分大小写再找。
/// 最多 [`ENTRY_MAX`] 字节。`epub` 是压缩包的字节。
pub fn epub_entry(epub: &[u8], name: &str) -> Result<Vec<u8>, Error> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(epub)).map_err(|_| Error::Damaged)?;
    let exact = z.index_for_name(name);
    let index = exact
        .or_else(|| {
            z.file_names()
                .position(|n| n.is_ok_and(|n| n.eq_ignore_ascii_case(name)))
        })
        .ok_or(Error::Io(std::io::ErrorKind::NotFound))?;
    let f = z.by_index(index).map_err(|_| Error::Damaged)?;
    limited(f, ENTRY_MAX)?.ok_or(Error::Damaged)
}

/// EPUB 的封面图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    /// 压缩包里的完整路径。
    pub path: String,
    /// 照字节认的类型：`image/jpeg`、`image/png`、`image/gif`、`image/webp`、`image/svg+xml`。
    pub mime: &'static str,
    /// 原样的字节。
    pub bytes: Vec<u8>,
}

/// 取 EPUB 的封面，依次找：清单里带 `cover-image` 的（EPUB 3）、`<meta name="cover">`（EPUB 2）、
/// `guide` 里封面页的第一张图。不是图、加了密、读不到的往下找；都没有交 `None`。`epub` 是压缩包的字节。
pub fn epub_cover(epub: &[u8], opts: &Options) -> Result<Option<Cover>, Error> {
    opts.cancel.check()?;
    let z = zip::ZipArchive::new(std::io::Cursor::new(epub)).map_err(|_| Error::Damaged)?;
    let names = z
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .collect();
    Reader::new(Zipped { z }, names, opts).cover()
}

/// 按开头的字节认图。
fn image_mime(b: &[u8]) -> Option<&'static str> {
    Some(match b {
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "image/webp",
        _ if svg_root(&String::from_utf8_lossy(&b[..b.len().min(4096)])) => "image/svg+xml",
        _ => return None,
    })
}

/// 第一个元素是不是 `<svg>`（跳过声明和注释）；里面嵌着 `<svg>` 的 XHTML 不算。
fn svg_root(head: &str) -> bool {
    let mut s = head.trim_start_matches('\u{feff}').trim_start();
    loop {
        let end = match s {
            _ if s.starts_with("<?") => "?>",
            _ if s.starts_with("<!--") => "-->",
            _ if s.starts_with("<!") => ">",
            _ => return s.starts_with("<svg"),
        };
        let Some((_, rest)) = s.split_once(end) else {
            return false;
        };
        s = rest.trim_start();
    }
}

/// 文件夹是不是 EPUB（Apple Books 把导入的书存成文件夹，名字照旧以 `.epub` 结尾）。
pub(crate) fn is_folder(path: &Path) -> bool {
    path.join("META-INF").join("container.xml").is_file()
}

/// 读文件夹形式的 EPUB。不跟随符号链接。
pub(crate) fn read_folder(path: &Path, opts: &Options) -> Result<Document, Error> {
    opts.cancel.check()?;
    let mut names = Vec::new();
    walk(path, "", &mut names)?;
    let folder = Folder {
        root: path.to_path_buf(),
        names: names.iter().cloned().collect(),
    };
    let (book, bytes) = Reader::new(folder, names, opts).book_counting()?;
    Ok(document(book, bytes))
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), Error> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if kind.is_dir() {
            walk(&entry.path(), &rel, out)?;
        } else if kind.is_file() {
            out.push(rel);
        }
        if out.len() > FOLDER_FILES_MAX {
            return Err(Error::Damaged);
        }
    }
    Ok(())
}

// ---------- 容器：压缩包或文件夹 ----------

trait Archive {
    /// 读一个文件，最多 `limit` 字节；没有这个文件、读不了（坏了、不认识的压缩方式）交 `None`，超了报 `TooLarge`。
    fn bytes(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Error>;
}

struct Zipped<'a> {
    z: zip::ZipArchive<std::io::Cursor<&'a [u8]>>,
}

impl Archive for Zipped<'_> {
    fn bytes(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Error> {
        let Ok(f) = self.z.by_name(name) else {
            return Ok(None);
        };
        limited(f, limit)
    }
}

struct Folder {
    root: PathBuf,
    names: HashSet<String>,
}

impl Archive for Folder {
    fn bytes(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Error> {
        if !self.names.contains(name) {
            return Ok(None);
        }
        let Ok(f) = std::fs::File::open(self.root.join(name)) else {
            return Ok(None);
        };
        limited(f, limit)
    }
}

fn limited(r: impl Read, limit: u64) -> Result<Option<Vec<u8>>, Error> {
    let mut buf = Vec::new();
    match r.take(limit.saturating_add(1)).read_to_end(&mut buf) {
        Ok(_) if buf.len() as u64 > limit => Err(Error::TooLarge { limit }),
        Ok(_) => Ok(Some(buf)),
        Err(_) => Ok(None),
    }
}

/// 读容器里的文件：记着解压了多少（总量不超过 `Options::max_bytes`），文件名对不上时不分大小写再找一次。
struct Reader<'o, A> {
    archive: A,
    names: HashSet<String>,
    lower: HashMap<String, String>,
    used: u64,
    opts: &'o Options,
    fallback: Option<&'static Enc>,
}

impl<'o, A: Archive> Reader<'o, A> {
    fn new(archive: A, names: Vec<String>, opts: &'o Options) -> Self {
        let lower = names
            .iter()
            .map(|n| (n.to_lowercase(), n.clone()))
            .collect();
        let fallback = opts
            .encoding
            .as_deref()
            .and_then(|l| Enc::for_label(l.trim().as_bytes()));
        Self {
            archive,
            names: names.into_iter().collect(),
            lower,
            used: 0,
            opts,
            fallback,
        }
    }

    /// 压缩包里真有的名字：先照原样，再不分大小写。
    fn actual(&self, name: &str) -> Option<String> {
        if self.names.contains(name) {
            return Some(name.to_string());
        }
        self.lower.get(&name.to_lowercase()).cloned()
    }

    fn raw(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(actual) = self.actual(name) else {
            return Ok(None);
        };
        let left = self.opts.max_bytes.saturating_sub(self.used);
        let limit = ENTRY_MAX.min(left);
        let got = self.archive.bytes(&actual, limit).map_err(|e| match e {
            Error::TooLarge { .. } if left < ENTRY_MAX => Error::TooLarge {
                limit: self.opts.max_bytes,
            },
            other => other,
        })?;
        if let Some(b) = &got {
            self.used += b.len() as u64;
        }
        Ok(got)
    }

    fn text(&mut self, name: &str) -> Result<Option<String>, Error> {
        Ok(self.raw(name)?.map(|b| decode_text(&b, self.fallback)))
    }

    /// 读完一本，另交回一共读了多少字节（文件夹形式的书没有「文件大小」）。
    fn book_counting(mut self) -> Result<(Book, u64), Error> {
        let book = self.read_book()?;
        Ok((book, self.used))
    }

    fn book(mut self) -> Result<Book, Error> {
        self.read_book()
    }

    /// `META-INF/container.xml` 指的 OPF。
    fn opf_path(&mut self) -> Result<String, Error> {
        let container = self.text("META-INF/container.xml")?.ok_or(Error::Damaged)?;
        let container = markup::parse(&container);
        let path = container
            .find(&|e| e.name == "rootfile" && e.attr("full-path").is_some())
            .and_then(|e| e.attr("full-path"))
            .ok_or(Error::Damaged)?;
        Ok(path.trim_start_matches('/').to_string())
    }

    fn cover(mut self) -> Result<Option<Cover>, Error> {
        let opf_path = self.opf_path()?;
        let encrypted = self.encrypted()?;
        if encrypted.contains(&opf_path) {
            return Err(Error::Drm);
        }
        let opf_text = self.text(&opf_path)?.ok_or(Error::Damaged)?;
        let opf = markup::parse(&opf_text);
        let package = opf.find(&|e| e.name == "package").ok_or(Error::Damaged)?;
        let items: Vec<(&str, String, &str)> = package
            .child("manifest")
            .into_iter()
            .flat_map(Element::elements)
            .filter(|e| e.name == "item")
            .filter_map(|e| {
                let (path, _) = resolve(&opf_path, e.attr("href")?);
                Some((
                    e.attr("id").unwrap_or(""),
                    path,
                    e.attr("properties").unwrap_or(""),
                ))
            })
            .collect();
        let mut ids = HashMap::new();
        let mut tried = HashSet::new();
        for (id, path, properties) in &items {
            if properties.split_whitespace().any(|p| p == "cover-image")
                && let Some(cover) = self.image(path, &encrypted, &mut tried)?
            {
                return Ok(Some(cover));
            }
            ids.entry(*id).or_insert(path.as_str());
        }
        let metas = package
            .child("metadata")
            .into_iter()
            .flat_map(Element::elements)
            .filter(|e| e.name == "meta" && e.attr("name") == Some("cover"))
            .filter_map(|e| e.attr("content"));
        let mut seen = HashSet::new();
        for id in metas.filter(|id| seen.insert(*id)) {
            let resolved;
            let path = if let Some(&path) = ids.get(id) {
                path
            } else {
                resolved = resolve(&opf_path, id).0;
                &resolved
            };
            if let Some(cover) = self.image(path, &encrypted, &mut tried)? {
                return Ok(Some(cover));
            }
        }
        let pages = package
            .child("guide")
            .into_iter()
            .flat_map(Element::elements)
            .filter(|e| {
                e.name == "reference"
                    && e.attr("type")
                        .is_some_and(|t| t.eq_ignore_ascii_case("cover"))
            })
            .filter_map(|e| e.attr("href"))
            .map(|href| resolve(&opf_path, href).0);
        let mut guides = HashSet::new();
        for page in pages {
            let Some((page, bytes)) = self.cover_file(&page, &encrypted, &mut guides)? else {
                continue;
            };
            if let Some(mime) = image_mime(&bytes) {
                return Ok(Some(Cover {
                    path: page,
                    mime,
                    bytes,
                }));
            }
            let text = decode_text(&bytes, self.fallback);
            let doc = markup::parse(&text);
            let first = doc.find(&|e| image_href(e).is_some());
            if let Some(href) = first.and_then(image_href) {
                let (path, _) = resolve(&page, href);
                if let Some(cover) = self.image(&path, &encrypted, &mut tried)? {
                    return Ok(Some(cover));
                }
            }
        }
        Ok(None)
    }

    /// 封面候选按实际路径去重，超过解压预算的跳过。
    fn cover_file(
        &mut self,
        path: &str,
        encrypted: &HashSet<String>,
        seen: &mut HashSet<String>,
    ) -> Result<Option<(String, Vec<u8>)>, Error> {
        self.opts.cancel.check()?;
        let Some(actual) = self.actual(path) else {
            return Ok(None);
        };
        if encrypted.contains(&actual) || !seen.insert(actual.clone()) {
            return Ok(None);
        }
        let bytes = match self.raw(&actual) {
            Err(Error::TooLarge { .. }) => None,
            other => other?,
        };
        Ok(bytes.map(|bytes| (actual, bytes)))
    }

    fn image(
        &mut self,
        path: &str,
        encrypted: &HashSet<String>,
        seen: &mut HashSet<String>,
    ) -> Result<Option<Cover>, Error> {
        let Some((path, bytes)) = self.cover_file(path, encrypted, seen)? else {
            return Ok(None);
        };
        Ok(image_mime(&bytes).map(|mime| Cover { path, mime, bytes }))
    }

    fn read_book(&mut self) -> Result<Book, Error> {
        let opf_path = self.opf_path()?;
        // 版权保护：先看 encryption.xml 里加密了哪些文件
        let encrypted = self.encrypted()?;
        if encrypted.contains(&opf_path) {
            return Err(Error::Drm);
        }
        let opf_text = self.text(&opf_path)?.ok_or(Error::Damaged)?;
        let opf = markup::parse(&opf_text);
        let package = opf.find(&|e| e.name == "package").ok_or(Error::Damaged)?;
        let mut book = Book::default();
        if let Some(meta) = package.child("metadata") {
            let all = |name: &str| {
                meta.elements()
                    .filter(|e| e.name == name)
                    .map(|e| e.text())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
            };
            book.title = all("title").into_iter().next().unwrap_or_default();
            book.language = all("language").into_iter().next().unwrap_or_default();
            book.creators = all("creator");
            book.publisher = all("publisher").into_iter().next().unwrap_or_default();
            book.date = all("date").into_iter().next().unwrap_or_default();
            book.identifiers = all("identifier");
            // 书的标识：package 的 unique-identifier 指的那一个
            if let Some(uid) = package.attr("unique-identifier") {
                book.identifier = meta
                    .elements()
                    .find(|e| e.name == "identifier" && e.id() == Some(uid))
                    .map(|e| e.text())
                    .filter(|t| !t.is_empty());
            }
        }
        let mut manifest: HashMap<String, Item> = HashMap::new();
        if let Some(m) = package.child("manifest") {
            for it in m.elements().filter(|e| e.name == "item") {
                let (Some(id), Some(href)) = (it.attr("id"), it.attr("href")) else {
                    continue;
                };
                let (path, _) = resolve(&opf_path, href);
                manifest.insert(
                    id.to_string(),
                    Item {
                        href: path,
                        media_type: it.attr("media-type").unwrap_or("").to_string(),
                        properties: it.attr("properties").unwrap_or("").to_string(),
                    },
                );
            }
        }
        let spine_el = package.child("spine");
        let mut path_bytes = 0;
        let spine: Vec<String> = spine_el
            .map(|s| {
                s.elements()
                    .filter(|e| e.name == "itemref" && e.attr("linear") != Some("no"))
                    .filter_map(|e| e.attr("idref"))
                    .filter_map(|id| manifest.get(id))
                    .filter(|i| {
                        i.media_type.contains("html")
                            || i.href.ends_with("html")
                            || i.href.ends_with(".htm")
                    })
                    .map(|i| {
                        self.opts.cancel.check()?;
                        path_bytes += i.href.len() as u64;
                        if path_bytes > self.opts.max_bytes {
                            return Err(Error::TooLarge {
                                limit: self.opts.max_bytes,
                            });
                        }
                        Ok(i.href.clone())
                    })
                    .collect::<Result<Vec<_>, Error>>()
            })
            .transpose()?
            .unwrap_or_default();
        if spine.is_empty() {
            return Err(Error::Damaged);
        }
        // 加了密的正文、目录：读不了；别的（图片之类）只记一句
        let textual: HashSet<&str> = manifest
            .values()
            .filter(|i| {
                i.media_type.contains("html")
                    || i.media_type.contains("xml")
                    || i.properties.split_whitespace().any(|p| p == "nav")
            })
            .map(|i| i.href.as_str())
            .chain(spine.iter().map(String::as_str))
            .collect();
        if encrypted.iter().any(|f| textual.contains(f.as_str())) {
            return Err(Error::Drm);
        }
        if !encrypted.is_empty() {
            book.warnings.push(format!(
                "有 {} 个文件（图片之类）加了密，跳过。",
                encrypted.len()
            ));
        }

        // 目录：EPUB 3 的 nav 优先，没有就用 ncx
        let nav_item = manifest
            .values()
            .find(|i| i.properties.split_whitespace().any(|p| p == "nav"))
            .map(|i| i.href.clone());
        let ncx_item = spine_el
            .and_then(|s| s.attr("toc"))
            .and_then(|id| manifest.get(id))
            .map(|i| i.href.clone())
            .or_else(|| {
                manifest
                    .values()
                    .find(|i| i.media_type == "application/x-dtbncx+xml")
                    .map(|i| i.href.clone())
            });
        let mut page_list: Vec<(String, Option<String>, String)> = Vec::new();
        if let Some(nav_path) = &nav_item
            && let Some(text) = self.text(nav_path)?
        {
            let doc = markup::parse(&text);
            if let Some(toc) = doc.find(&|e| e.name == "nav" && e.has_semantic("toc")) {
                nav_entries(toc, nav_path, 1, &mut book.toc);
            }
            if let Some(pl) = doc.find(&|e| e.name == "nav" && e.has_semantic("page-list")) {
                let mut links = Vec::new();
                pl.find_all(&|e| e.name == "a" && e.attr("href").is_some(), &mut links);
                for a in links {
                    let (file, frag) = resolve(nav_path, a.attr("href").unwrap_or(""));
                    page_list.push((file, frag, a.text()));
                }
                if !page_list.is_empty() {
                    book.page_source = Some(PageSource::Nav);
                }
            }
        }
        if let Some(ncx_path) = &ncx_item
            && let Some(text) = self.text(ncx_path)?
        {
            let doc = markup::parse(&text);
            if book.toc.is_empty()
                && let Some(map) = doc.find(&|e| e.name == "navmap")
            {
                ncx_entries(map, ncx_path, 1, &mut book.toc);
            }
            if page_list.is_empty()
                && let Some(pl) = doc.find(&|e| e.name == "pagelist")
            {
                let mut targets = Vec::new();
                pl.find_all(&|e| e.name == "pagetarget", &mut targets);
                for t in targets {
                    let label = t.child("navlabel").map(|l| l.text()).unwrap_or_default();
                    let label = if label.is_empty() {
                        t.attr("value").unwrap_or("").to_string()
                    } else {
                        label
                    };
                    if let Some(src) = t.child("content").and_then(|c| c.attr("src")) {
                        let (file, frag) = resolve(ncx_path, src);
                        page_list.push((file, frag, label));
                    }
                }
                if !page_list.is_empty() {
                    book.page_source = Some(PageSource::Ncx);
                }
            }
        }
        if page_list.is_empty() {
            // EPUB 2 的 page-map.xml：清单里登记的，或者就在压缩包里
            let pm = manifest
                .values()
                .find(|i| i.media_type == "application/oebps-page-map+xml")
                .map(|i| i.href.clone())
                .or_else(|| {
                    let mut found: Vec<&String> = self
                        .names
                        .iter()
                        .filter(|n| n.rsplit('/').next() == Some("page-map.xml"))
                        .collect();
                    found.sort();
                    found.first().map(|n| (*n).clone())
                });
            if let Some(pm) = pm
                && let Some(text) = self.text(&pm)?
            {
                let doc = markup::parse(&text);
                let mut pages = Vec::new();
                doc.find_all(&|e| e.name == "page", &mut pages);
                for p in pages {
                    let (Some(href), Some(name)) = (p.attr("href"), p.attr("name")) else {
                        continue;
                    };
                    let (file, frag) = resolve(&pm, href);
                    page_list.push((file, frag, name.trim().to_string()));
                }
                if !page_list.is_empty() {
                    book.page_source = Some(PageSource::PageMap);
                }
            }
        }

        // 页码表里的文件可能是拆分之前的名字（calibre 把 book1.html 拆成 book1_split_000.html…）：换成实际的文件
        let spine_set: HashSet<&String> = spine.iter().collect();
        let mut page_ids: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut page_starts: HashMap<String, String> = HashMap::new();
        let mut unresolved = 0;
        for (file, frag, name) in &page_list {
            if name.is_empty() {
                continue;
            }
            let candidates: Vec<String> = if spine_set.contains(file) {
                vec![file.clone()]
            } else {
                split_files(file, &spine)
            };
            if candidates.is_empty() {
                unresolved += 1;
                continue;
            }
            match frag {
                Some(f) => {
                    for c in &candidates {
                        page_ids
                            .entry(c.clone())
                            .or_default()
                            .insert(f.clone(), name.clone());
                    }
                }
                None => {
                    page_starts
                        .entry(candidates[0].clone())
                        .or_insert_with(|| name.clone());
                }
            }
        }
        if unresolved > 0 {
            book.warnings.push(format!(
                "页码表里有 {unresolved} 项指向找不到的文件，跳过。"
            ));
        }
        let anchors_only = page_list.is_empty();

        for (n, file) in spine.iter().enumerate() {
            self.opts.cancel.check()?;
            let Some(raw) = self.raw(file)? else {
                book.warnings
                    .push(format!("书脊里的 {file} 读不到，跳过。"));
                continue;
            };
            // 没写进 encryption.xml 的加密（Kobo 这类，钥匙在阅读器里）：正文本身就是密文
            if looks_encrypted(&raw) {
                return Err(Error::Drm);
            }
            let text = decode_text(&raw, self.fallback);
            let root = markup::parse(&text);
            let ids = page_ids.get(file);
            let mut doc = extract(&root, file, ids, anchors_only);
            doc.spine = n as u32 + 1;
            if let Some(start) = page_starts.get(file) {
                if let Some(first) = doc.blocks.first_mut() {
                    if first.pages.first().is_none_or(|(at, _)| *at > 0) {
                        first.pages.insert(0, (0, start.clone()));
                    }
                } else {
                    doc.blocks.push(Block {
                        tag: "#page".into(),
                        pages: vec![(0, start.clone())],
                        ..Default::default()
                    });
                }
            }
            book.docs.push(doc);
        }
        if anchors_only
            && book
                .docs
                .iter()
                .any(|d| d.blocks.iter().any(|b| !b.pages.is_empty()))
        {
            book.page_source = Some(PageSource::Anchors);
        }
        book.spine = spine;
        Ok(book)
    }

    /// `META-INF/encryption.xml` 里加密了的文件（容器里的完整路径），只混淆字体的不算。
    fn encrypted(&mut self) -> Result<HashSet<String>, Error> {
        let Some(text) = self.text("META-INF/encryption.xml")? else {
            return Ok(HashSet::new());
        };
        let doc = markup::parse(&text);
        let mut data = Vec::new();
        doc.find_all(&|e| e.name == "encrypteddata", &mut data);
        let mut out = HashSet::new();
        for d in data {
            let alg = d
                .find(&|e| e.name == "encryptionmethod")
                .and_then(|e| e.attr("algorithm"))
                .unwrap_or("");
            if FONT_OBFUSCATION.contains(&alg.trim()) {
                continue;
            }
            if let Some(uri) = d
                .find(&|e| e.name == "cipherreference")
                .and_then(|e| e.attr("uri"))
            {
                let (path, _) = resolve("", uri);
                let path = self.actual(&path).unwrap_or(path);
                out.insert(path);
            }
        }
        Ok(out)
    }
}

/// 正文的字节像不像密文：XHTML 去掉 BOM 和开头的空白以后总是 `<` 起头；不是的，开头 1 KB 里有 NUL 或者不是 UTF-8，
/// 就当加了密。没有 BOM 的 UTF-16（`<\0`、`\0<` 起头）不算。
fn looks_encrypted(buf: &[u8]) -> bool {
    if buf.starts_with(&[0xEF, 0xBB, 0xBF])
        || buf.starts_with(&[0xFF, 0xFE])
        || buf.starts_with(&[0xFE, 0xFF])
    {
        return false;
    }
    let start = buf
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(buf.len());
    let rest = &buf[start..];
    if rest.is_empty() || rest.starts_with(b"<") || rest.starts_with(&[0, b'<']) {
        return false;
    }
    let head = &rest[..rest.len().min(1024)];
    if head.contains(&0) {
        return true;
    }
    // 结尾截断的多字节字不算错
    match std::str::from_utf8(head) {
        Ok(_) => false,
        Err(e) => e.error_len().is_some() || e.valid_up_to() + 4 < head.len(),
    }
}

/// 字节 → 文字：去掉 BOM；UTF-16 也认；不是 UTF-8 时照文件里声明的编码（或调用方给的）解；都不行就把坏字节换成替换符。
fn decode_text(buf: &[u8], fallback: Option<&'static Enc>) -> String {
    if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&buf[3..]).into_owned();
    }
    if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
        let le = buf[0] == 0xFF;
        let units: Vec<u16> = buf[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes(*c)
                } else {
                    u16::from_be_bytes(*c)
                }
            })
            .collect();
        return String::from_utf16_lossy(&units);
    }
    match std::str::from_utf8(buf) {
        Ok(s) => s.to_string(),
        Err(_) => match crate::encoding::declared(buf).or(fallback) {
            Some(enc) => enc.decode_without_bom_handling(buf).0.into_owned(),
            None => String::from_utf8_lossy(buf).into_owned(),
        },
    }
}

// ---------- 照搬 Pith 的数据结构（位置改成按字节） ----------

#[derive(Clone, Debug, PartialEq)]
struct TocEntry {
    label: String,
    /// 在压缩包里的完整路径
    file: String,
    fragment: Option<String>,
    /// 从 1 起
    depth: u32,
}

/// 块：一段文字（段落、标题、列表项……）和它的位置信息。
#[derive(Clone, Debug, Default, PartialEq)]
struct Block {
    /// 块元素的名字（p、h2、blockquote、li……）
    tag: String,
    /// 外层的块元素（由外到里）
    ancestors: Vec<String>,
    /// 自己和外层元素的 epub:type / role（小写）
    semantics: Vec<String>,
    text: String,
    /// 块里出现的 id 和它们在文字里的位置（按字节）
    ids: Vec<(String, usize)>,
    /// 注释的引用标记：不进正文，记下位置、标记和指向
    noterefs: Vec<RawNote>,
    /// 段内分页：位置（按字节）和页码
    pages: Vec<(usize, String)>,
    /// 全是粗体或链接
    emphatic: bool,
    /// 图：位置（按字节）、压缩包里的路径、alt
    images: Vec<(usize, String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
struct RawNote {
    at: usize,
    marker: String,
    /// 指向的 (文件, id)
    target: Option<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Doc {
    file: String,
    /// 在书脊里是第几项（从 1 起，`linear="no"` 的不算）
    spine: u32,
    blocks: Vec<Block>,
    /// 出现在第一块之前、或不在任何块里的 id
    loose_ids: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Book {
    title: String,
    language: String,
    creators: Vec<String>,
    publisher: String,
    date: String,
    identifiers: Vec<String>,
    identifier: Option<String>,
    toc: Vec<TocEntry>,
    spine: Vec<String>,
    /// 按书脊顺序
    docs: Vec<Doc>,
    page_source: Option<PageSource>,
    warnings: Vec<String>,
}

struct Item {
    href: String,
    media_type: String,
    properties: String,
}

/// 这个元素指向的图：`<img src>`，封面页常用的 `<svg><image xlink:href>`。
fn image_href(e: &Element) -> Option<&str> {
    match e.name.as_str() {
        "img" => e.attr("src"),
        "image" => e.attr("xlink:href").or_else(|| e.attr("href")),
        _ => None,
    }
    .filter(|h| !h.is_empty() && !h.starts_with("data:") && !h.contains("://"))
}

/// `a/b/c.xhtml` 里引用 `../d.xhtml#x` → (`a/d.xhtml`, Some("x"))
fn resolve(base_file: &str, href: &str) -> (String, Option<String>) {
    let (path, fragment) = match href.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f))),
        None => (href, None),
    };
    if path.is_empty() {
        return (base_file.to_string(), fragment);
    }
    let path = percent_decode(path);
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        base_file.split('/').collect()
    };
    if !path.starts_with('/') {
        parts.pop();
    }
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    (parts.join("/"), fragment)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && s.is_char_boundary(i + 3)
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `dir/book1.html` → 书脊里的 `dir/book1_split_000.html`、`dir/book1_split_001.html`…
fn split_files(file: &str, spine: &[String]) -> Vec<String> {
    let (stem, ext) = match file.rsplit_once('.') {
        Some((s, e)) => (s, e),
        None => (file, ""),
    };
    let prefix = format!("{stem}_split_");
    spine
        .iter()
        .filter(|s| s.starts_with(&prefix) && s.ends_with(&format!(".{ext}")))
        .cloned()
        .collect()
}

fn nav_entries(el: &Element, base: &str, depth: u32, out: &mut Vec<TocEntry>) {
    for child in el.elements() {
        match child.name.as_str() {
            "ol" | "ul" => nav_entries(child, base, depth, out),
            "li" => {
                let link = child.elements().find(|e| e.name == "a" || e.name == "span");
                if let Some(a) = link {
                    let label = a.text();
                    if let Some(href) = a.attr("href") {
                        let (file, fragment) = resolve(base, href);
                        out.push(TocEntry {
                            label,
                            file,
                            fragment,
                            depth,
                        });
                    }
                }
                for sub in child
                    .elements()
                    .filter(|e| e.name == "ol" || e.name == "ul")
                {
                    nav_entries(sub, base, depth + 1, out);
                }
            }
            _ => nav_entries(child, base, depth, out),
        }
    }
}

fn ncx_entries(el: &Element, base: &str, depth: u32, out: &mut Vec<TocEntry>) {
    for p in el.elements().filter(|e| e.name == "navpoint") {
        let label = p.child("navlabel").map(|l| l.text()).unwrap_or_default();
        if let Some(src) = p.child("content").and_then(|c| c.attr("src")) {
            let (file, fragment) = resolve(base, src);
            out.push(TocEntry {
                label,
                file,
                fragment,
                depth,
            });
        }
        ncx_entries(p, base, depth + 1, out);
    }
}

// ---------- 正文 → 块 ----------

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "pre"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "figure"
            | "figcaption"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "caption"
            | "address"
            | "main"
            | "center"
            | "hr"
            | "body"
            | "html"
    )
}

/// 叶子块：里面的文字合成一块（再嵌块元素就拆开）
fn makes_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "li"
            | "dt"
            | "dd"
            | "pre"
            | "figcaption"
            | "caption"
            | "td"
            | "th"
            | "address"
            | "section"
            | "aside"
            | "article"
            | "header"
            | "footer"
            | "center"
            | "body"
    )
}

/// 空白：合并、去掉首尾时算的那些（不换行空格、全角空格不算，照 Pith）。
fn is_space(c: char) -> bool {
    c.is_whitespace() && c != '\u{A0}' && c != '\u{3000}'
}

/// 一块正在攒的文字：空白合并（`pre` 里照留），位置按字节算。
#[derive(Default)]
struct Builder {
    text: String,
    /// 上一个字是空白（或还没有字）
    space: bool,
    ids: Vec<(String, usize)>,
    noterefs: Vec<RawNote>,
    pages: Vec<(usize, String)>,
    images: Vec<(usize, String, String)>,
    /// 粗体或链接里的字数、全部字数（判断「全是粗体或链接」）
    emphatic_chars: usize,
    plain_chars: usize,
}

impl Builder {
    fn new() -> Self {
        Self {
            space: true,
            ..Default::default()
        }
    }

    fn at(&self) -> usize {
        self.text.len()
    }

    fn push_text(&mut self, s: &str, emphatic: bool) {
        for c in s.chars() {
            if is_space(c) {
                if !self.space && !self.text.is_empty() {
                    self.text.push(' ');
                }
                self.space = true;
                continue;
            }
            self.push_char(c, emphatic);
        }
    }

    /// `pre` 里的字：空白和换行照留（`\r\n`、`\r` 换成 `\n`）。
    fn push_pre(&mut self, s: &str, emphatic: bool) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        for c in s.chars() {
            if is_space(c) {
                self.text.push(c);
                self.space = true;
                continue;
            }
            self.push_char(c, emphatic);
        }
    }

    fn push_char(&mut self, c: char, emphatic: bool) {
        self.text.push(c);
        self.space = false;
        if emphatic {
            self.emphatic_chars += 1;
        } else {
            self.plain_chars += 1;
        }
    }

    fn line_break(&mut self) {
        // 行尾的空格换成换行
        if self.text.ends_with(' ') {
            self.text.pop();
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.space = true;
    }

    /// 表格里的分隔：格之间一个制表符，行之间一个换行（普通段落的空白都合并成空格，所以正文里的制表符只会来自表格）
    fn separator(&mut self, c: char) {
        if self.text.ends_with(' ') {
            self.text.pop();
        }
        self.text.push(c);
        self.space = true;
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.ids.is_empty() && self.pages.is_empty()
    }

    /// 收尾：去掉首尾空白，位置跟着挪。`pre` 只去掉开头的空行和结尾的空白，行首的缩进留着。
    fn finish(mut self, tag: &str, ancestors: &[String], semantics: &[String]) -> Block {
        let pre = tag == "pre";
        let keep_lead = |c: char| c.is_whitespace() && c != '\u{A0}';
        let lead = if pre {
            let t = self.text.trim_start_matches(keep_lead);
            let skipped = &self.text[..self.text.len() - t.len()];
            skipped.rfind('\n').map_or(0, |i| i + 1)
        } else {
            self.text.len() - self.text.trim_start_matches(keep_lead).len()
        };
        let text = self.text[lead..].trim_end_matches(keep_lead).to_string();
        let len = text.len();
        let fix = |at: usize| at.saturating_sub(lead).min(len);
        for (_, at) in &mut self.ids {
            *at = fix(*at);
        }
        for n in &mut self.noterefs {
            n.at = fix(n.at);
        }
        for (at, _) in &mut self.pages {
            *at = fix(*at);
        }
        for (at, ..) in &mut self.images {
            *at = fix(*at);
        }
        let emphatic = self.plain_chars == 0 && self.emphatic_chars > 0;
        Block {
            tag: tag.to_string(),
            ancestors: ancestors.to_vec(),
            semantics: semantics.to_vec(),
            text,
            ids: self.ids,
            noterefs: self.noterefs,
            pages: self.pages,
            emphatic,
            images: self.images,
        }
    }
}

struct Walker<'a> {
    file: &'a str,
    page_ids: Option<&'a HashMap<String, String>>,
    anchors_only: bool,
    blocks: Vec<Block>,
    loose: Vec<String>,
    loose_pages: Vec<String>,
    loose_ids: Vec<(String, usize)>,
    /// 只有图的空块留下的图（路径、alt）：记在下一块的开头
    loose_images: Vec<(String, String)>,
    /// 在 `pre` 里
    pre: usize,
}

/// 注释引用的标记：［1］ [1] (1) 1 * † ‡
fn note_marker(text: &str) -> Option<String> {
    let t = text.trim();
    let inner = t
        .trim_start_matches(['［', '[', '(', '（', '〔'])
        .trim_end_matches(['］', ']', ')', '）', '〕'])
        .trim();
    if !inner.is_empty() && inner.len() <= 4 && inner.chars().all(|c| c.is_ascii_digit()) {
        return Some(inner.to_string());
    }
    if !t.is_empty()
        && t.chars().all(|c| matches!(c, '*' | '†' | '‡' | '§'))
        && t.chars().count() <= 3
    {
        return Some(t.to_string());
    }
    None
}

fn page_name_from_id(id: &str) -> Option<String> {
    let lower = id.to_ascii_lowercase();
    let rest = lower.strip_prefix("page")?;
    let rest = rest.trim_start_matches(['_', '-', '.']);
    if rest.is_empty() || rest.len() > 8 || !rest.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // 罗马数字页码（前言）只认小写字母 ivxlcdm
    if rest.chars().all(|c| c.is_ascii_digit()) || rest.chars().all(|c| "ivxlcdm".contains(c)) {
        return Some(id[id.len() - rest.len()..].to_string());
    }
    None
}

impl Walker<'_> {
    fn semantics_of(e: &Element) -> Vec<String> {
        let mut out = Vec::new();
        for key in ["epub:type", "role"] {
            if let Some(v) = e.attr(key) {
                out.extend(v.split_whitespace().map(|w| w.to_ascii_lowercase()));
            }
        }
        out
    }

    fn push(&self, b: &mut Builder, s: &str, emphatic: bool) {
        if self.pre > 0 {
            b.push_pre(s, emphatic);
        } else {
            b.push_text(s, emphatic);
        }
    }

    /// 一个元素是不是分页标记；是的话返回页码
    fn page_mark(&self, e: &Element) -> Option<String> {
        if let Some(id) = e.id() {
            if let Some(map) = self.page_ids
                && let Some(name) = map.get(id)
            {
                return Some(name.clone());
            }
            if self.anchors_only
                && let Some(name) = page_name_from_id(id)
            {
                return Some(name);
            }
        }
        if e.has_semantic("pagebreak") {
            let name = e
                .attr("title")
                .or_else(|| e.attr("aria-label"))
                .map(str::to_string)
                .unwrap_or_else(|| e.text());
            let name = name
                .trim()
                .trim_start_matches(['p', 'P'])
                .trim_start_matches(['.', ' '])
                .to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
        None
    }

    fn walk(&mut self, e: &Element, ancestors: &mut Vec<String>, semantics: &mut Vec<String>) {
        let mine = Self::semantics_of(e);
        let pushed = mine.len();
        semantics.extend(mine);
        if e.name == "table"
            && let Some(rows) = data_table(e)
        {
            self.table(e, &rows, ancestors, semantics);
            semantics.truncate(semantics.len() - pushed);
            return;
        }
        if !makes_block(&e.name) {
            // 不出块的容器（ul、排版用的 table……）：只往里走
            ancestors.push(e.name.clone());
            for n in &e.children {
                if let Node::Element(c) = n {
                    self.walk(c, ancestors, semantics);
                }
            }
            ancestors.pop();
            semantics.truncate(semantics.len() - pushed);
            return;
        }
        let pre = e.name == "pre";
        self.pre += usize::from(pre);
        let mut b = Builder::new();
        // 容器自己的 id 和分页记在第一块上
        if let Some(id) = e.id() {
            self.loose.push(id.to_string());
        }
        if let Some(p) = self.page_mark(e) {
            self.loose_pages.push(p);
        }
        self.take_loose(&mut b);
        ancestors.push(e.name.clone());
        for n in &e.children {
            match n {
                Node::Text(t) => self.push(&mut b, t, false),
                Node::Element(c) if is_block(&c.name) && c.name != "hr" => {
                    self.flush(
                        &mut b,
                        &e.name,
                        &ancestors[..ancestors.len() - 1],
                        semantics,
                    );
                    self.walk(c, ancestors, semantics);
                }
                Node::Element(c) if c.name == "hr" => {
                    self.flush(
                        &mut b,
                        &e.name,
                        &ancestors[..ancestors.len() - 1],
                        semantics,
                    );
                }
                Node::Element(c) => self.inline(c, &mut b, false),
            }
        }
        ancestors.pop();
        self.flush(&mut b, &e.name, ancestors, semantics);
        self.pre -= usize::from(pre);
        semantics.truncate(semantics.len() - pushed);
    }

    /// 一张数据表格 → 一块：一行一行，格之间用制表符。格里的分页点、id、注释引用照记
    fn table(
        &mut self,
        e: &Element,
        rows: &[Vec<&Element>],
        ancestors: &[String],
        semantics: &[String],
    ) {
        let mut b = Builder::new();
        if let Some(id) = e.id() {
            self.loose.push(id.to_string());
        }
        if let Some(p) = self.page_mark(e) {
            self.loose_pages.push(p);
        }
        self.take_loose(&mut b);
        for (r, row) in rows.iter().enumerate() {
            if r > 0 {
                b.separator('\n');
            }
            for (c, cell) in row.iter().enumerate() {
                if c > 0 {
                    b.separator('\t');
                }
                self.cell(cell, &mut b);
            }
        }
        self.flush(&mut b, "table", ancestors, semantics);
    }

    /// 表格的一格：里面的块元素不另起一块，用空格隔开
    fn cell(&mut self, e: &Element, b: &mut Builder) {
        if let Some(id) = e.id() {
            b.ids.push((id.to_string(), b.at()));
        }
        if let Some(p) = self.page_mark(e) {
            b.pages.push((b.at(), p));
        }
        for n in &e.children {
            match n {
                Node::Text(t) => self.push(b, t, false),
                Node::Element(c) if is_block(&c.name) => {
                    b.push_text(" ", false);
                    self.cell(c, b);
                    b.push_text(" ", false);
                }
                Node::Element(c) => self.inline(c, b, false),
            }
        }
    }

    fn take_loose(&mut self, b: &mut Builder) {
        for id in self.loose.drain(..) {
            b.ids.push((id, 0));
        }
        for p in self.loose_pages.drain(..) {
            b.pages.push((0, p));
        }
        for (src, alt) in self.loose_images.drain(..) {
            b.images.push((0, src, alt));
        }
    }

    fn flush(&mut self, b: &mut Builder, tag: &str, ancestors: &[String], semantics: &[String]) {
        let done = std::mem::replace(b, Builder::new());
        if done.is_empty() {
            // 空块：id 和分页留给下一块
            for (id, _) in done.ids {
                self.loose.push(id);
            }
            for (_, p) in done.pages {
                self.loose_pages.push(p);
            }
            for (_, src, alt) in done.images {
                self.loose_images.push((src, alt));
            }
            return;
        }
        self.blocks.push(done.finish(tag, ancestors, semantics));
    }

    fn inline(&mut self, e: &Element, b: &mut Builder, emphatic: bool) {
        if let Some(id) = e.id() {
            b.ids.push((id.to_string(), b.at()));
        }
        if let Some(p) = self.page_mark(e) {
            b.pages.push((b.at(), p));
            // 分页标记里的字（「110」）不是正文
            if e.has_semantic("pagebreak") {
                return;
            }
        }
        if e.name == "br" {
            b.line_break();
            return;
        }
        if e.name == "img" {
            // 图记下位置和路径；很短的 alt（「※」「图」这类）照旧当字
            if let Some(src) = e
                .attr("src")
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with("data:"))
            {
                let (path, _) = resolve(self.file, src);
                b.images
                    .push((b.at(), path, e.attr("alt").unwrap_or("").trim().to_string()));
            }
            if let Some(alt) = e
                .attr("alt")
                .filter(|a| !a.trim().is_empty() && a.chars().count() <= 4)
            {
                b.push_text(alt, emphatic);
            }
            return;
        }
        // 注释引用：上标里的「［1］」、epub:type="noteref" 的链接
        if let Some(r) = self.noteref(e) {
            b.noterefs.push(RawNote { at: b.at(), ..r });
            // 引用标记里的 id（回链用的锚点）照记
            let mut inner = Vec::new();
            e.find_all(&|x| x.id().is_some(), &mut inner);
            for x in inner {
                if let Some(id) = x.id()
                    && Some(id) != e.id()
                {
                    b.ids.push((id.to_string(), b.at()));
                }
            }
            return;
        }
        let emph = emphatic
            || matches!(e.name.as_str(), "b" | "strong" | "a")
            || e.attr("class")
                .is_some_and(|c| c.split_whitespace().any(|w| w == "bold"));
        for n in &e.children {
            match n {
                Node::Text(t) => self.push(b, t, emph),
                Node::Element(c) => self.inline(c, b, emph),
            }
        }
    }

    fn noteref(&self, e: &Element) -> Option<RawNote> {
        let is_sup = e.name == "sup";
        let links = {
            let mut v = Vec::new();
            e.find_all(
                &|x| x.name == "a" && x.attr("href").is_some_and(|h| h.contains('#')),
                &mut v,
            );
            v
        };
        let semantic = e.has_semantic("noteref") || links.iter().any(|a| a.has_semantic("noteref"));
        let link_ok = e.name == "a" && e.attr("href").is_some_and(|h| h.contains('#'));
        // 上标里要有链接才算（没有链接的上标可能是指数「x²」）；单独的链接要标了 noteref
        if !(semantic || (is_sup && !links.is_empty())) {
            return None;
        }
        let marker = note_marker(&e.text())?;
        let target = links
            .first()
            .or(if link_ok { Some(&e) } else { None })
            .and_then(|a| a.attr("href"))
            .map(|h| resolve(self.file, h))
            .and_then(|(f, frag)| frag.map(|x| (f, x)));
        Some(RawNote {
            at: 0,
            marker,
            target,
        })
    }
}

/// 一格最多多少字还算数据表格（再长就是拿表格排版的正文，照旧一格一块）
const TABLE_CELL_MAX: usize = 300;

/// 数据表格的行和格；不是数据表格（有很长的格、或者只有一格）返回 None
fn data_table(table: &Element) -> Option<Vec<Vec<&Element>>> {
    fn rows<'a>(e: &'a Element, out: &mut Vec<Vec<&'a Element>>) {
        for c in e.elements() {
            match c.name.as_str() {
                "tr" => out.push(
                    c.elements()
                        .filter(|x| x.name == "td" || x.name == "th")
                        .collect(),
                ),
                "caption" => out.push(vec![c]),
                "thead" | "tbody" | "tfoot" => rows(c, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    rows(table, &mut out);
    out.retain(|r| !r.is_empty());
    let cells = out.iter().map(|r| r.len()).sum::<usize>();
    if cells < 2
        || out
            .iter()
            .flatten()
            .any(|c| c.text().chars().count() > TABLE_CELL_MAX)
    {
        return None;
    }
    Some(out)
}

fn extract(
    root: &Element,
    file: &str,
    page_ids: Option<&HashMap<String, String>>,
    anchors_only: bool,
) -> Doc {
    let mut w = Walker {
        file,
        page_ids,
        anchors_only,
        blocks: Vec::new(),
        loose: Vec::new(),
        loose_pages: Vec::new(),
        loose_ids: Vec::new(),
        loose_images: Vec::new(),
        pre: 0,
    };
    let body = root.find(&|e| e.name == "body").unwrap_or(root);
    w.walk(body, &mut Vec::new(), &mut Vec::new());
    // 最后剩下的图（正文末尾只有图）：挂到最后一块的末尾；一块都没有就不收
    if let Some(last) = w.blocks.last_mut() {
        let end = last.text.len();
        for (src, alt) in w.loose_images.drain(..) {
            last.images.push((end, src, alt));
        }
    }
    // 最后剩下的 id 和分页（文件末尾的空锚点）：挂到最后一块的末尾
    if !w.loose.is_empty() || !w.loose_pages.is_empty() {
        let n = w.blocks.len();
        if n > 0 {
            let last = &mut w.blocks[n - 1];
            let end = last.text.len();
            for id in w.loose.drain(..) {
                last.ids.push((id, end));
            }
            for p in w.loose_pages.drain(..) {
                last.pages.push((end, p));
            }
        } else {
            for id in w.loose.drain(..) {
                w.loose_ids.push((id, 0));
            }
            if !w.loose_pages.is_empty() {
                w.blocks.push(Block {
                    tag: "#page".into(),
                    pages: w.loose_pages.drain(..).map(|p| (0, p)).collect(),
                    ..Default::default()
                });
            }
        }
    }
    Doc {
        file: file.to_string(),
        spine: 0,
        blocks: w.blocks,
        loose_ids: w.loose_ids,
    }
}

/// 块里有没有这个 id（目录项的 #片段 落在哪一块）
fn block_with_id(doc: &Doc, id: &str) -> Option<usize> {
    doc.blocks
        .iter()
        .position(|b| b.ids.iter().any(|(x, _)| x == id))
}

// ---------- 块 → 单元 ----------

/// 单元的种类：`h1`–`h6` 标题，`li`、`dt`、`dd` 列表项，`blockquote` 引用，`pre` 代码，数据表格是表格；
/// 别的看最近的一层 `li` / `blockquote` / `pre`，都没有就是段落。
fn kind_of(b: &Block) -> UnitKind {
    let by_tag = |t: &str| match t {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(UnitKind::Heading {
            level: t.as_bytes()[1] - b'0',
        }),
        "li" | "dt" | "dd" => Some(UnitKind::ListItem),
        "blockquote" => Some(UnitKind::Quote),
        "pre" => Some(UnitKind::Code),
        "table" => Some(UnitKind::Table),
        _ => None,
    };
    if let Some(k) = by_tag(&b.tag) {
        return k;
    }
    b.ancestors
        .iter()
        .rev()
        .filter(|a| matches!(a.as_str(), "li" | "dt" | "dd" | "blockquote" | "pre"))
        .find_map(|a| by_tag(a))
        .unwrap_or(UnitKind::Paragraph)
}

/// 读完的书 → 文档：单元按书脊顺序；`chapter` 是单元之前最近的目录项（带上级：「第一部 › 一」）；`paragraph` 是这一章里第几块
/// （标题、没有字的块不算，它们是 0）；`page` 是单元开头所在的纸书页码（前面的单元带过来的，或单元开头的分页点）。
fn document(book: Book, bytes: u64) -> Document {
    let mut warnings = book.warnings;
    let mut units: Vec<Unit> = Vec::new();
    let mut doc_start: HashMap<&str, usize> = HashMap::new();
    for d in &book.docs {
        doc_start.insert(d.file.as_str(), units.len());
        for b in &d.blocks {
            units.push(unit(b, d));
        }
    }
    // 目录项 → 在单元里的起点
    let mut entries: Vec<(usize, &TocEntry)> = Vec::new();
    let mut skipped = 0;
    for e in &book.toc {
        let doc = book.docs.iter().find(|d| d.file == e.file).or_else(|| {
            let split = split_files(&e.file, &book.spine);
            split
                .first()
                .and_then(|f| book.docs.iter().find(|d| &d.file == f))
        });
        let Some(doc) = doc else {
            skipped += 1;
            continue;
        };
        let offset = match &e.fragment {
            Some(f) => block_with_id(doc, f).unwrap_or(0),
            None => 0,
        };
        let pos = doc_start[doc.file.as_str()] + offset;
        if pos < units.len() {
            entries.push((pos, e));
        }
    }
    if skipped > 0 {
        warnings.push(format!("目录里有 {skipped} 项指向书脊以外的文件，跳过。"));
    }
    // 每个目录项的路径：「第一部 › 一」（按目录的层级，空的标题不算）
    let mut paths: Vec<String> = Vec::with_capacity(entries.len());
    let mut stack: Vec<(u32, String)> = Vec::new();
    for (_, e) in &entries {
        while stack.last().is_some_and(|(d, _)| *d >= e.depth) {
            stack.pop();
        }
        stack.push((e.depth, e.label.trim().to_string()));
        let parts: Vec<&str> = stack
            .iter()
            .map(|(_, l)| l.as_str())
            .filter(|l| !l.is_empty())
            .collect();
        paths.push(parts.join(" › "));
    }
    let mut by_pos: Vec<usize> = (0..entries.len()).collect();
    by_pos.sort_by_key(|&i| entries[i].0);
    // 章、段、页
    let mut next = by_pos.iter().peekable();
    let mut chapter = String::new();
    let mut paragraph = 0u32;
    let mut page: Option<String> = None;
    for (i, u) in units.iter_mut().enumerate() {
        while let Some(&&k) = next.peek()
            && entries[k].0 <= i
        {
            chapter.clone_from(&paths[k]);
            paragraph = 0;
            next.next();
        }
        let start_page = u
            .breaks
            .iter()
            .rfind(|b| b.at == 0)
            .map(|b| b.page.clone())
            .or_else(|| page.clone());
        if let Some(last) = u.breaks.last() {
            page = Some(last.page.clone());
        }
        let counted = !u.text.is_empty() && !matches!(u.kind, UnitKind::Heading { .. });
        if counted {
            paragraph += 1;
        }
        if let Loc::Epub {
            chapter: c,
            paragraph: p,
            page: pg,
            ..
        } = &mut u.loc
        {
            c.clone_from(&chapter);
            *p = if counted { paragraph } else { 0 };
            *pg = start_page;
        }
    }
    // 目录树：每项的位置是它指到的那一块（是没有字的锚点块时，取同一份正文里后面第一块有字的），章名是它的路径
    let mut outline: Vec<OutlineItem> = Vec::new();
    for (k, (pos, e)) in entries.iter().enumerate() {
        let file = |u: &Unit| match &u.loc {
            Loc::Epub { file, .. } => file.clone(),
            _ => String::new(),
        };
        let here = file(&units[*pos]);
        let at = units[*pos..]
            .iter()
            .take_while(|u| file(u) == here)
            .position(|u| !u.text.is_empty())
            .map_or(*pos, |p| pos + p);
        let mut loc = units[at].loc.clone();
        if let Loc::Epub { chapter, .. } = &mut loc {
            chapter.clone_from(&paths[k]);
        }
        OutlineItem::insert(
            &mut outline,
            OutlineItem {
                title: e.label.trim().to_string(),
                level: e.depth.min(u8::MAX as u32) as u8,
                loc,
                children: vec![],
            },
        );
    }
    let some = |s: String| (!s.is_empty()).then_some(s);
    let meta = Meta {
        title: some(book.title),
        creators: book.creators,
        language: some(book.language),
        publisher: some(book.publisher),
        date: some(book.date),
        identifiers: book.identifiers.clone(),
        identifier: book
            .identifier
            .or_else(|| book.identifiers.into_iter().next()),
        page_source: book.page_source,
        bytes,
        warnings,
        ..Meta::default()
    };
    Document {
        format: Format::Epub,
        meta,
        outline,
        units,
    }
}

fn unit(b: &Block, d: &Doc) -> Unit {
    let loc = Loc::Epub {
        spine: d.spine,
        file: d.file.clone(),
        chapter: String::new(),
        paragraph: 0,
        page: None,
    };
    let mut u = Unit::new(loc, kind_of(b), b.text.clone());
    u.breaks = b
        .pages
        .iter()
        .map(|(at, page)| PageBreak {
            at: *at,
            page: page.clone(),
        })
        .collect();
    u.ids = b
        .ids
        .iter()
        .map(|(id, at)| Anchor {
            id: id.clone(),
            at: *at,
        })
        .collect();
    u.noterefs = b
        .noterefs
        .iter()
        .map(|n| NoteRef {
            at: n.at,
            marker: n.marker.clone(),
            target: n
                .target
                .as_ref()
                .map(|(f, id)| format!("{f}#{id}"))
                .unwrap_or_default(),
        })
        .collect();
    u.images = b
        .images
        .iter()
        .map(|(at, src, alt)| ImageRef {
            at: *at,
            src: src.clone(),
            alt: alt.clone(),
        })
        .collect();
    u.html = Some(HtmlHints {
        tag: b.tag.clone(),
        ancestors: b.ancestors.clone(),
        semantics: b.semantics.clone(),
        emphatic: b.emphatic,
    });
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_cover() {
        struct Count(usize);
        impl Archive for Count {
            fn bytes(&mut self, name: &str, _: u64) -> Result<Option<Vec<u8>>, Error> {
                let bytes = match name {
                    "META-INF/container.xml" => {
                        b"<container><rootfile full-path='b.opf'/></container>".to_vec()
                    }
                    "b.opf" => {
                        let refs = "<meta name='cover' content='x'/>".repeat(32);
                        let item = "<item id='x' href='bad'/>";
                        format!("<package><metadata>{refs}</metadata><manifest>{item}</manifest></package>")
                            .into_bytes()
                    }
                    "bad" => {
                        self.0 += 1;
                        assert_eq!(self.0, 1);
                        Vec::new()
                    }
                    _ => return Ok(None),
                };
                Ok(Some(bytes))
            }
        }
        let names = ["META-INF/container.xml", "b.opf", "bad"]
            .map(String::from)
            .to_vec();
        assert!(
            Reader::new(Count(0), names, &Options::default())
                .cover()
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn encrypted_bytes_are_told_from_text() {
        assert!(!looks_encrypted(b"  \n<?xml version=\"1.0\"?><html/>"));
        assert!(!looks_encrypted(b"\xEF\xBB\xBF<html/>"));
        assert!(!looks_encrypted(b"<\0h\0t\0m\0l\0>\0"));
        assert!(!looks_encrypted(b"\0<\0h\0t\0m\0l"));
        assert!(!looks_encrypted(b""));
        // GBK 的 XHTML 照样 `<` 起头
        let (gbk, _, _) = encoding_rs::GBK.encode("<p>中文</p>");
        assert!(!looks_encrypted(&gbk));
        // 不是 `<` 起头的明文也不算（坏了，但不是加密）
        assert!(!looks_encrypted("正文没有标签".as_bytes()));
        let cipher: Vec<u8> = (0..512u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        assert!(looks_encrypted(&cipher));
        assert!(looks_encrypted(b"\x93\x11\x00\xab"));
    }

    #[test]
    fn resolves_relative_paths() {
        assert_eq!(
            resolve("OEBPS/content.opf", "text/c1.xhtml"),
            ("OEBPS/text/c1.xhtml".into(), None)
        );
        assert_eq!(
            resolve("OEBPS/text/nav.xhtml", "../text/c%201.xhtml#p_5"),
            ("OEBPS/text/c 1.xhtml".into(), Some("p_5".into()))
        );
        assert_eq!(
            resolve("a/b.html", "#x"),
            ("a/b.html".into(), Some("x".into()))
        );
        assert_eq!(
            resolve("content.opf", "1/OEBPS/html/book1.html"),
            ("1/OEBPS/html/book1.html".into(), None)
        );
        // 往上跳不出压缩包
        assert_eq!(
            resolve("content.opf", "../../etc/passwd"),
            ("etc/passwd".into(), None)
        );
    }

    #[test]
    fn blocks_keep_small_caps_and_record_marks() {
        let root = markup::parse(
            r#"<html><body><h2><a id="page_109"/><a id="ch01"/>CHAPTER I</h2><p>T<small>HE</small> greatest <a id="page_110"/>improvement<sup><a href="n.html#n1">［1］</a></sup> here.</p><blockquote>A side note</blockquote><div><p>inner</p>tail text</div></body></html>"#,
        );
        let doc = extract(&root, "c.html", None, true);
        let b = &doc.blocks;
        assert_eq!(b.len(), 5);
        assert_eq!(b[0].text, "CHAPTER I");
        assert_eq!(b[0].pages, vec![(0, "109".to_string())]);
        assert_eq!(b[1].text, "THE greatest improvement here.");
        assert_eq!(b[1].pages, vec![(13, "110".to_string())]);
        assert_eq!(b[1].noterefs.len(), 1);
        assert_eq!(b[1].noterefs[0].marker, "1");
        assert_eq!(b[1].noterefs[0].at, 24);
        assert_eq!(
            b[1].noterefs[0].target,
            Some(("n.html".into(), "n1".into()))
        );
        assert_eq!(b[2].tag, "blockquote");
        assert_eq!(b[3].text, "inner");
        assert_eq!(b[3].ancestors, vec!["body".to_string(), "div".to_string()]);
        assert_eq!(b[4].text, "tail text");
    }

    #[test]
    fn positions_are_bytes() {
        let root = markup::parse(
            r#"<body><p>第一句话。<a id="page_7"/>第二句<sup><a href="n.html#n2">［2］</a></sup>。</p></body>"#,
        );
        let doc = extract(&root, "c.html", None, true);
        let b = &doc.blocks[0];
        assert_eq!(b.text, "第一句话。第二句。");
        let at = "第一句话。".len();
        assert_eq!(b.pages, vec![(at, "7".to_string())]);
        assert_eq!(b.noterefs[0].at, "第一句话。第二句".len());
        assert_eq!(&b.text[b.pages[0].0..], "第二句。");
    }

    #[test]
    fn data_tables_become_one_block() {
        let root = markup::parse(
            r#"<body><p>before</p><table id="t1"><tr><th>Years</th><th><p>Price</p></th></tr><tr><td>1202</td><td><a id="page_300"/>12<sup><a href="n.html#n1">1</a></sup></td></tr><tr><td></td><td>3</td></tr></table><p>after</p></body>"#,
        );
        let doc = extract(&root, "c.html", None, true);
        assert_eq!(doc.blocks.len(), 3);
        let t = &doc.blocks[1];
        assert_eq!(t.tag, "table");
        assert_eq!(t.text, "Years\tPrice\n1202\t12\n\t3");
        assert_eq!(t.pages, vec![(17, "300".to_string())]);
        assert_eq!(t.noterefs[0].at, 19);
        assert_eq!(block_with_id(&doc, "t1"), Some(1));
        // 拿表格排版的正文（格里是长段落）照旧一格一块
        let long = "word ".repeat(80);
        let root = markup::parse(&format!(
            "<body><table><tr><td><p>{long}</p></td><td><p>short</p></td></tr></table></body>"
        ));
        let doc = extract(&root, "c.html", None, true);
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.blocks[0].tag, "p");
    }

    #[test]
    fn line_breaks_and_emphasis() {
        let root = markup::parse(
            r#"<body><p><a href="toc.html"><span class="bold">第一章</span></a><br/><span class="bold">论分工</span></p><p>普通<b>粗</b></p></body>"#,
        );
        let doc = extract(&root, "c.html", None, true);
        assert_eq!(doc.blocks[0].text, "第一章\n论分工");
        assert!(doc.blocks[0].emphatic);
        assert!(!doc.blocks[1].emphatic);
    }

    #[test]
    fn pre_keeps_its_lines() {
        let root = markup::parse(
            "<body><pre>\n    fn main() {\n        <span>println!(\"hi\");</span>\n    }\n</pre><p>a   b</p></body>",
        );
        let doc = extract(&root, "c.html", None, true);
        assert_eq!(
            doc.blocks[0].text,
            "    fn main() {\n        println!(\"hi\");\n    }"
        );
        assert_eq!(doc.blocks[1].text, "a b");
    }

    #[test]
    fn reads_are_limited() {
        let data = [b'a'; 100];
        assert_eq!(limited(&data[..], 100).unwrap().unwrap().len(), 100);
        assert_eq!(
            limited(&data[..], 99).unwrap_err(),
            Error::TooLarge { limit: 99 }
        );
    }

    #[test]
    fn page_ids_only_look_like_pages() {
        assert_eq!(page_name_from_id("page_110").as_deref(), Some("110"));
        assert_eq!(page_name_from_id("page-xii").as_deref(), Some("xii"));
        assert_eq!(page_name_from_id("pagebreak"), None);
        assert_eq!(page_name_from_id("filepos103460"), None);
        assert_eq!(note_marker("［12］").as_deref(), Some("12"));
        assert_eq!(note_marker("*").as_deref(), Some("*"));
        assert_eq!(note_marker("note"), None);
    }

    #[test]
    fn declared_encoding_is_used_when_not_utf8() {
        let (gbk, _, _) = encoding_rs::GBK.encode(
            "<?xml version=\"1.0\" encoding=\"gb2312\"?><html><body><p>中文</p></body></html>",
        );
        assert!(decode_text(&gbk, None).contains("<p>中文</p>"));
        // 没声明、调用方给了
        let (gbk, _, _) = encoding_rs::GBK.encode("<html><body><p>中文</p></body></html>");
        assert!(decode_text(&gbk, Some(encoding_rs::GBK)).contains("中文"));
        assert!(decode_text(&gbk, None).contains('\u{FFFD}'));
    }

    #[test]
    fn kinds_follow_tags_and_ancestors() {
        let b = |tag: &str, anc: &[&str]| Block {
            tag: tag.into(),
            ancestors: anc.iter().map(|s| s.to_string()).collect(),
            text: "x".into(),
            ..Default::default()
        };
        assert_eq!(kind_of(&b("h3", &[])), UnitKind::Heading { level: 3 });
        assert_eq!(kind_of(&b("p", &["body", "ol", "li"])), UnitKind::ListItem);
        assert_eq!(kind_of(&b("p", &["body", "blockquote"])), UnitKind::Quote);
        assert_eq!(kind_of(&b("td", &["body", "table"])), UnitKind::Paragraph);
        assert_eq!(kind_of(&b("table", &["body"])), UnitKind::Table);
        assert_eq!(kind_of(&b("div", &["body"])), UnitKind::Paragraph);
    }
}
