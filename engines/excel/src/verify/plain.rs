//! 核对自己的一份前缀改写（写入器的在 `xmlns.rs`，核对不用它）：别的程序写的包里，主命名空间绑在前缀上的部件
//! （`<x:worksheet>`）calamine 读不全（共享字符串读不到），核对前把新旧两份都改写成默认命名空间再读。
//! 这里用 quick-xml 的命名空间解析逐个元素换名，和写入器的按字扫描是两种做法。另查写入器改写过的部件里
//! 没有带前缀的主命名空间元素（`docs/decisions.md`「复制表和别的程序写的文件」）。

use crate::error::{Error, Result};
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::{NsReader, Writer};
use std::borrow::Cow;
use std::io::{Cursor, Read, Write};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// 根元素是不是带前缀的主命名空间元素。
fn prefixed_root(xml: &str) -> bool {
    let mut r = NsReader::from_str(xml);
    loop {
        match r.read_resolved_event() {
            Ok((ns, Event::Start(e) | Event::Empty(e))) => {
                return e.name().prefix().is_some()
                    && matches!(ns, ResolveResult::Bound(Namespace(n)) if n == MAIN);
            }
            Ok((_, Event::Eof)) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 整份改写：主命名空间的元素去掉前缀，根上声明默认命名空间。默认命名空间在哪里另有所指的认不出，交 `None`。
fn rewrite(xml: &str) -> Option<String> {
    let mut r = NsReader::from_str(xml);
    let mut w = Writer::new(Vec::with_capacity(xml.len() + 80));
    let mut root = true;
    loop {
        let (ns, ev) = r.read_resolved_event().ok()?;
        let main = matches!(ns, ResolveResult::Bound(Namespace(n)) if n == MAIN);
        let ev = match ev {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                for a in e.attributes().with_checks(false).flatten() {
                    if a.key.as_ref() == "xmlns" && a.value.as_ref() != MAIN {
                        return None;
                    }
                }
                let name = e.name();
                let local: &str = if main {
                    name.local_name().into_inner()
                } else {
                    name.as_ref()
                };
                let rest: &str = &e[name.as_ref().len()..];
                let has_default = e
                    .attributes()
                    .with_checks(false)
                    .flatten()
                    .any(|a| a.key.as_ref() == "xmlns");
                let decl = if root && !has_default {
                    format!(" xmlns=\"{MAIN}\"")
                } else {
                    String::new()
                };
                root = false;
                let start = BytesStart::from_content(format!("{local}{decl}{rest}"), local.len())
                    .into_owned();
                if matches!(ev, Event::Empty(_)) {
                    Event::Empty(start)
                } else {
                    Event::Start(start)
                }
            }
            Event::End(ref e) => {
                let name = e.name();
                let local: &str = if main {
                    name.local_name().into_inner()
                } else {
                    name.as_ref()
                };
                Event::End(BytesEnd::new(local.to_string()))
            }
            other => other,
        };
        w.write_event(ev).ok()?;
    }
    String::from_utf8(w.into_inner()).ok()
}

/// 包里的 XML 部件：(名字, 解压后的字节)；上限照 `max`。
fn parts(bytes: &[u8], max: u64) -> Result<Vec<(String, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Error::VerifyFailed)?;
    let mut out = vec![];
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|_| Error::VerifyFailed)?;
        let name = f.name().unwrap_or_default().to_string();
        let mut b = vec![];
        f.take(max.saturating_add(1))
            .read_to_end(&mut b)
            .map_err(|_| Error::VerifyFailed)?;
        if b.len() as u64 > max {
            return Err(Error::TooLarge {
                limit_mb: max / (1024 * 1024),
            });
        }
        out.push((name, b));
    }
    Ok(out)
}

/// 核对读的那份：没有带前缀的主命名空间部件、共享字符串和样式也在 calamine 找的地方（工作簿目录下的
/// `sharedStrings.xml`、`styles.xml`）就原样交回；不然把带前缀的部件改写、在 calamine 找的地方放一份共享字符串和
/// 样式（原来的留着），别的照原压缩字节复制，重新打包。
pub(crate) fn plain(bytes: &[u8], max: u64) -> Result<Cow<'_, [u8]>> {
    let pkg = super::pkg::Zip::open(bytes, max)?;
    let wb = pkg.workbook()?;
    let xl = wb.rsplit_once('/').map_or("", |(d, _)| d);
    let mut extra: Vec<(String, Vec<u8>)> = vec![];
    for rel in pkg.rels(&wb)? {
        let file = match rel.kind.as_str() {
            "sharedStrings" => "sharedStrings.xml",
            "styles" => "styles.xml",
            _ => continue,
        };
        let want = if xl.is_empty() {
            file.to_string()
        } else {
            format!("{xl}/{file}")
        };
        if pkg.name(&want).is_none()
            && let Some(b) = pkg.bytes(&rel.target)?
        {
            let b = match std::str::from_utf8(&b) {
                Ok(t) if prefixed_root(t) => rewrite(t).map_or(b.clone(), String::into_bytes),
                _ => b,
            };
            extra.push((want, b));
        }
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Error::VerifyFailed)?;
    let mut changed: Vec<(usize, String)> = vec![];
    for (i, (name, b)) in parts(bytes, max)?.into_iter().enumerate() {
        if !name.to_ascii_lowercase().ends_with(".xml") {
            continue;
        }
        let Ok(text) = String::from_utf8(b) else {
            continue;
        };
        if prefixed_root(&text)
            && let Some(new) = rewrite(&text)
        {
            changed.push((i, new));
        }
    }
    if changed.is_empty() && extra.is_empty() {
        return Ok(Cow::Borrowed(bytes));
    }
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len())));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        match changed.iter().find(|(k, _)| *k == i) {
            Some((_, text)) => {
                let name = zip
                    .by_index_raw(i)
                    .map_err(|_| Error::VerifyFailed)?
                    .name()
                    .unwrap_or_default()
                    .to_string();
                out.start_file(name, opts)
                    .map_err(|_| Error::VerifyFailed)?;
                out.write_all(text.as_bytes())
                    .map_err(|_| Error::VerifyFailed)?;
            }
            None => {
                let f = zip.by_index_raw(i).map_err(|_| Error::VerifyFailed)?;
                out.raw_copy_file(f).map_err(|_| Error::VerifyFailed)?;
            }
        }
    }
    for (name, b) in extra {
        out.start_file(name, opts)
            .map_err(|_| Error::VerifyFailed)?;
        out.write_all(&b).map_err(|_| Error::VerifyFailed)?;
    }
    Ok(Cow::Owned(
        out.finish().map_err(|_| Error::VerifyFailed)?.into_inner(),
    ))
}

/// 写入器改写过的部件（和原文件比字节不一样、或新加的 `.xml`）里，根上不该再有带前缀的主命名空间元素。
pub(crate) fn prefixes_gone(before: &[u8], after: &[u8], max: u64) -> Result<()> {
    let old = parts(before, max)?;
    for (name, b) in parts(after, max)? {
        if !name.to_ascii_lowercase().ends_with(".xml") {
            continue;
        }
        if old.iter().any(|(n, ob)| *n == name && *ob == b) {
            continue;
        }
        if let Ok(text) = std::str::from_utf8(&b)
            && prefixed_root(text)
        {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_drops_main_prefixes_only() {
        let xml = "<?xml version=\"1.0\"?><x:sst xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:a=\"A\"><x:si><x:t>a&amp;b</x:t></x:si><a:x/></x:sst>";
        assert!(prefixed_root(xml));
        let out = rewrite(xml).unwrap();
        assert_eq!(
            out,
            "<?xml version=\"1.0\"?><sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:a=\"A\"><si><t>a&amp;b</t></si><a:x/></sst>"
        );
        assert!(!prefixed_root(&out));
        assert_eq!(
            rewrite(
                "<x:a xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><b xmlns=\"B\"/></x:a>"
            ),
            None
        );
    }
}
