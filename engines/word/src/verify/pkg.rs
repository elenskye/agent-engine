//! 核对用的包读法：直接用 `zip` 和 `roxmltree` 读写出的字节，自己找正文部件、换算关系的路径。
//! 不经过 `Package::read`、`Document::open`、`patch` 里的路径换算和 `engine_core::opc`：那些读入、写出都在用，
//! 有错会两边一起错。读的都是引擎刚写出的文件，不另设上限；Strict 的在读入时已经换成常规写法。

use std::io::{Cursor, Read};

use crate::document::Document;
use crate::package::{Entry, Package, relationships};
use crate::{Error, NS_W, Result};

/// 读出全部部件，照包里的先后。
pub(crate) fn read(bytes: &[u8]) -> Result<Package> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(Error::damaged)?;
    let mut entries: Vec<Entry> = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(Error::damaged)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().map_err(Error::damaged)?.into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|e| Error::damaged(e).in_part(&name))?;
        entries.push(Entry {
            name,
            data,
            changed: false,
        });
    }
    Ok(Package::from_entries(entries))
}

/// 读出来，认准正文部件：根关系指的那个，解析得了，根是 `w:document`。
pub(crate) fn open(bytes: &[u8]) -> Result<Document> {
    let pkg = read(bytes)?;
    if pkg.get("[Content_Types].xml").is_none() {
        return Err(Error::Missing("[Content_Types].xml".into()));
    }
    let main = relationships(&pkg, "_rels/.rels")
        .into_iter()
        .find(|(_, ty, _, mode)| ty.ends_with("/officeDocument") && mode != "External")
        .map_or("word/document.xml".into(), |r| target_of("", &r.2));
    let src = pkg.get_str(&main)?;
    let tree = super::parse(&src).map_err(|e| e.in_part(&main))?;
    if !tree.root_element().has_tag_name((NS_W, "document")) {
        return Err(Error::damaged("根元素不是 w:document").in_part(&main));
    }
    Ok(Document::from_parts(pkg, main))
}

/// 部件的关系文件在哪；空串是整个包的。
pub(crate) fn rels_path(part: &str) -> String {
    let mut path: Vec<&str> = part.split('/').collect();
    let file = format!("{}.rels", path.pop().unwrap_or_default());
    path.extend(["_rels", &file]);
    path.join("/")
}

/// 关系文件是哪个部件的；不是关系文件的没有。和读入时一样宽：`_rels/` 前面的原样接上。
pub(crate) fn owner_of(rels: &str) -> Option<String> {
    let at = rels.rfind("_rels/")?;
    let file = rels[at + "_rels/".len()..].strip_suffix(".rels")?;
    Some(rels[..at].to_string() + file)
}

/// 部件 `source` 的关系指的部件：从它所在的目录走起，`/` 开头的从包根走起，多余的 `..` 停在包根。
pub(crate) fn target_of(source: &str, target: &str) -> String {
    let mut at: Vec<&str> = source.split('/').collect();
    at.pop();
    if target.starts_with('/') {
        at.clear();
    }
    for step in target.split('/').filter(|s| !matches!(*s, "" | ".")) {
        if step == ".." {
            at.pop();
        } else {
            at.push(step);
        }
    }
    at.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch;

    /// 两份写法各写各的，说的得是同一件事。
    #[test]
    fn agrees_with_the_writer() {
        for (source, target) in [
            ("", "word/a.xml"),
            ("a/b.xml", "/x/./y"),
            ("a/b.xml", "../../x"),
            ("a/b/c.xml", "../d//e"),
            ("a.xml", "%20#p"),
        ] {
            let want = patch::resolve_target(source, target);
            assert_eq!(target_of(source, target), want, "{source} {target}");
        }
        for part in ["", "a.xml", "a/b/c.xml"] {
            let rels = rels_path(part);
            assert_eq!(rels, patch::rels_path(part));
            assert_eq!(owner_of(&rels).as_deref(), Some(part));
        }
        for rels in ["x_rels/a.rels", "a/b.xml", "d/_rels/a.xml"] {
            assert_eq!(owner_of(rels), patch::source_of_rels(rels), "{rels}");
        }
    }

    fn small() -> Package {
        let mut pkg = Package::new();
        pkg.set("[Content_Types].xml", b"<Types/>".to_vec());
        pkg.set(
            "_rels/.rels",
            br#"<Relationships><Relationship Id="a" Type="x/officeDocument" Target="/word/document.xml"/></Relationships>"#.to_vec(),
        );
        let main = format!(r#"<w:document xmlns:w="{NS_W}"><w:body/></w:document>"#);
        pkg.set("word/document.xml", main.into());
        pkg
    }

    #[test]
    fn broken_output_is_not_opened() {
        let whole = small();
        let bytes = whole.write().unwrap();
        assert_eq!(open(&bytes).unwrap().main_part(), "word/document.xml");
        assert!(open(&bytes[..bytes.len() / 2]).is_err());
        for (part, data) in [
            ("word/document.xml", "<w:document"),
            ("word/document.xml", "<a/>"),
            (
                "_rels/.rels",
                r#"<Relationships><Relationship Id="a" Type="x/officeDocument" Target="word/no.xml"/></Relationships>"#,
            ),
        ] {
            let mut pkg = whole.clone();
            pkg.set(part, data.into());
            assert!(open(&pkg.write().unwrap()).is_err(), "{part} {data}");
        }
        let mut pkg = whole.clone();
        pkg.remove("[Content_Types].xml");
        assert!(open(&pkg.write().unwrap()).is_err());
    }
}
