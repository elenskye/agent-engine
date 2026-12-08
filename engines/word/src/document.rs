//! 打开 Word 文件：先认格式，再分开报不是 docx、损坏、加了密码。
//!
//! 认格式只看文件头和压缩包里的部件名（`sniff`）；`Document::open` 再把正文部件整份解析一遍，坏了当场报。
//! 打开以后的读、结构摘要、纯文字、快照都在 `Document` 上。

use std::borrow::Cow;
use std::io::{Cursor, Read};

use engine_core::Cancel;
use engine_core::find::{Found, Query};
use zip::ZipArchive;

use crate::error::{Error, Format, Result};
use crate::find::{self, Scope, WordLoc};
use crate::outline::{self, Outline};
use crate::package::{Package, relationships};
use crate::read::{self, ReadOptions, Reading};
use crate::verify::{self, Snapshot};
use crate::{NS_W, xml};

const CFB_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const REL_OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_OFFICE_DOCUMENT_STRICT: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const NS_W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const ODT_MIME: &[u8] = b"application/vnd.oasis.opendocument.text";

/// 一份打开了的 Word 文件。
#[derive(Clone)]
pub struct Document {
    pkg: Package,
    main: String,
}

impl Document {
    /// 打开 .docx（.docm、.dotx、.dotm 也行）。不是 Word、坏了、加了密码分开报：
    /// `NotDocx { found }`（旧格式只能读文字）、`Damaged`、`Locked`；Strict Open XML 报 `Unsupported`。
    pub fn open(bytes: &[u8]) -> Result<Self> {
        match container(bytes) {
            Container::Zip => {}
            Container::Cfb => return Err(cfb_error(bytes)),
            Container::Rtf => return Err(Error::NotDocx { found: Format::Rtf }),
            Container::Other => {
                return Err(Error::NotDocx {
                    found: Format::Unknown,
                });
            }
        }
        let pkg = Package::read(bytes)?;
        let names = pkg.names();
        match zip_format(&names, |n| pkg.get(n).map(<[u8]>::to_vec)) {
            Format::Docx => {}
            found => return Err(Error::NotDocx { found }),
        }
        if pkg.get("[Content_Types].xml").is_none() {
            return Err(Error::Missing("[Content_Types].xml".into()));
        }
        let main = main_part(&pkg)?;
        let Some(raw) = pkg.get(&main) else {
            return Err(Error::Missing(main));
        };
        let text =
            std::str::from_utf8(raw).map_err(|_| Error::damaged("不是 UTF-8").in_part(&main))?;
        let tree = xml::parse(text).map_err(|e| e.in_part(&main))?;
        let root_ns = tree.ns.get(tree.root.prefix()).map(String::as_str);
        if root_ns == Some(NS_W_STRICT) {
            return Err(strict());
        }
        if tree.root.local() != "document" || root_ns != Some(NS_W) {
            return Err(Error::NotDocx {
                found: Format::OtherZip,
            });
        }
        Ok(Document { pkg, main })
    }

    /// 底下的包（读写部件用）
    pub fn package(&self) -> &Package {
        &self.pkg
    }

    pub fn into_package(self) -> Package {
        self.pkg
    }

    /// 正文部件在包里的路径，几乎总是 `word/document.xml`
    pub fn main_part(&self) -> &str {
        &self.main
    }

    /// 结构摘要：段落、样式用量、分节、表格（`outline::read`）
    pub fn outline(&self) -> Result<Outline> {
        outline::read(&self.view())
    }

    /// 读成纯文字：一段一行，表格一行一行、单元格用「 | 」隔开（`outline::doc_text`；知识库、规范文件用）
    pub fn text(&self) -> Result<String> {
        outline::doc_text(&self.view())
    }

    /// 按段落编号读给模型（设计稿 §4）
    pub fn read(&self, opts: &ReadOptions) -> Result<Reading> {
        read::read(&self.view(), opts)
    }

    /// 找一个词或一句话（设计稿 §4，engine-core 的 `Finder`）
    pub fn find(&self, query: &Query, scope: &Scope, cancel: &Cancel) -> Result<Found<WordLoc>> {
        let all = self.read(&ReadOptions {
            parts: scope.parts,
            ..ReadOptions::ALL
        })?;
        cancel.check()?;
        find::find(&all, query, scope, cancel)
    }

    /// 各故事部件的文字和结构、各部件的摘要（`verify::snapshot`），改文件前后比对用
    pub fn snapshot(&self) -> Result<Snapshot> {
        verify::snapshot(&self.view())
    }

    /// 读用的包。正文部件不叫 `word/document.xml`（极少见）时另拼一份：正文、它的关系，和关系指的样式、编号、
    /// 脚注、尾注、批注放到惯常的名字下（关系的目标改成包内的绝对路径），读、结构摘要、找、快照都照惯常的名字取。
    /// 只给读用，改文件不经过它。
    fn view(&self) -> Cow<'_, Package> {
        if self.main == "word/document.xml" {
            return Cow::Borrowed(&self.pkg);
        }
        let (dir, name) = match self.main.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", self.main.as_str()),
        };
        let rels_path = if dir.is_empty() {
            format!("_rels/{name}.rels")
        } else {
            format!("{dir}/_rels/{name}.rels")
        };
        let mut pkg = self.pkg.clone();
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        for (id, ty, target, mode) in relationships(&self.pkg, &rels_path) {
            let external = mode == "External";
            let path = resolve(dir, &target);
            let shown = if external {
                target.clone()
            } else {
                format!("/{path}")
            };
            xml.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="{}"{}/>"#,
                esc(&id),
                esc(&ty),
                esc(&shown),
                if mode.is_empty() {
                    String::new()
                } else {
                    format!(r#" TargetMode="{}""#, esc(&mode))
                }
            ));
            let canonical = match ty.rsplit('/').next() {
                Some("styles") => Some("word/styles.xml"),
                Some("numbering") => Some("word/numbering.xml"),
                Some("footnotes") => Some("word/footnotes.xml"),
                Some("endnotes") => Some("word/endnotes.xml"),
                Some("comments") => Some("word/comments.xml"),
                _ => None,
            };
            if let (false, Some(c), Some(bytes)) = (external, canonical, self.pkg.get(&path)) {
                pkg.set(c, bytes.to_vec());
            }
        }
        xml.push_str("</Relationships>");
        pkg.set("word/_rels/document.xml.rels", xml.into_bytes());
        if let Some(main) = self.pkg.get(&self.main) {
            pkg.set("word/document.xml", main.to_vec());
        }
        Cow::Owned(pkg)
    }
}

/// 关系的目标 → 包内路径（不带开头的 `/`）：相对的按 `dir` 拼，`..`、`.` 收掉
fn resolve(dir: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None if dir.is_empty() => target.to_string(),
        None => format!("{dir}/{target}"),
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 认格式：只看文件头和压缩包里的部件名，不解析 XML，不保证文件完好。App 拿它决定交给谁读
/// （`Docx` 交 `Document::open`，`Doc`、`Rtf`、`Odt`、`Pages` 只能读文字）。
pub fn sniff(bytes: &[u8]) -> Format {
    match container(bytes) {
        Container::Cfb => cfb_format(bytes),
        Container::Rtf => Format::Rtf,
        Container::Other => Format::Unknown,
        Container::Zip => {
            let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else {
                return Format::Unknown;
            };
            let names: Vec<String> = zip
                .file_names()
                .filter_map(|n| n.ok().map(|n| n.into_owned()))
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            zip_format(&names, |n| {
                let mut f = zip.by_name(n).ok()?;
                let mut head = Vec::new();
                f.by_ref().take(256).read_to_end(&mut head).ok()?;
                Some(head)
            })
        }
    }
}

enum Container {
    Zip,
    Cfb,
    Rtf,
    Other,
}

fn container(bytes: &[u8]) -> Container {
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        Container::Zip
    } else if bytes.starts_with(CFB_MAGIC) {
        Container::Cfb
    } else if bytes.starts_with(b"{\\rtf") {
        Container::Rtf
    } else {
        Container::Other
    }
}

/// OLE 复合文档里的流名是 UTF-16LE，写在目录扇区里；只认这两种，不解析整个复合文档。
fn has_utf16(bytes: &[u8], name: &str) -> bool {
    let pat: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(pat.len()).any(|w| w == pat.as_slice())
}

fn cfb_format(bytes: &[u8]) -> Format {
    if has_utf16(bytes, "EncryptedPackage") {
        Format::Encrypted
    } else if has_utf16(bytes, "WordDocument") {
        Format::Doc
    } else {
        Format::Unknown
    }
}

fn cfb_error(bytes: &[u8]) -> Error {
    match cfb_format(bytes) {
        Format::Encrypted => Error::Locked,
        found => Error::NotDocx { found },
    }
}

/// 按部件名认压缩包；`head` 取某个部件开头的字节（认 .odt 的 mimetype 用）。
fn zip_format(names: &[&str], mut head: impl FnMut(&str) -> Option<Vec<u8>>) -> Format {
    if names.contains(&"word/document.xml")
        || (names.contains(&"[Content_Types].xml") && names.iter().any(|n| n.starts_with("word/")))
    {
        Format::Docx
    } else if names.contains(&"mimetype")
        && head("mimetype").is_some_and(|h| h.starts_with(ODT_MIME))
    {
        Format::Odt
    } else if names.contains(&"Index/Document.iwa") {
        Format::Pages
    } else {
        Format::OtherZip
    }
}

fn strict() -> Error {
    Error::Unsupported(
        "这是 Strict Open XML 格式的 Word 文件，请在 Word 里另存为普通的 .docx".into(),
    )
}

/// 正文部件：`_rels/.rels` 里 officeDocument 关系指的部件；没有这份关系时退回 `word/document.xml`。
pub(crate) fn main_part(pkg: &Package) -> Result<String> {
    let rels = relationships(pkg, "_rels/.rels");
    if rels
        .iter()
        .any(|(_, ty, _, _)| ty == REL_OFFICE_DOCUMENT_STRICT)
    {
        return Err(strict());
    }
    match rels
        .iter()
        .find(|(_, ty, _, mode)| ty == REL_OFFICE_DOCUMENT && mode != "External")
    {
        Some((_, _, target, _)) => Ok(target
            .trim_start_matches('/')
            .trim_start_matches("./")
            .to_string()),
        None if pkg.get("word/document.xml").is_some() => Ok("word/document.xml".into()),
        None => Err(Error::Missing("word/document.xml".into())),
    }
}
