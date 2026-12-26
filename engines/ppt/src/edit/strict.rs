//! 只给补丁器换命名空间。数值、日期、正文和嵌入文件沿用原文。
use crate::{Error, Result};
use quick_xml::{Reader, events::Event};
use std::borrow::Cow;

const SPACES: &[(&str, &str)] = &[
    (super::P, "http://purl.oclc.org/ooxml/presentationml/main"),
    (super::A, "http://purl.oclc.org/ooxml/drawingml/main"),
    (
        super::R,
        "http://purl.oclc.org/ooxml/officeDocument/relationships",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
        "http://purl.oclc.org/ooxml/drawingml/chart",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/table",
        "http://purl.oclc.org/ooxml/drawingml/table",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/diagram",
        "http://purl.oclc.org/ooxml/drawingml/diagram",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing",
        "http://purl.oclc.org/ooxml/drawingml/spreadsheetDrawing",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
        "http://purl.oclc.org/ooxml/officeDocument/math",
    ),
];

pub(crate) fn namespaces(bytes: Vec<u8>, strict: bool) -> Result<Vec<u8>> {
    let invalid = || Error::Damaged("Strict 部件的 XML 无法改写".into());
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    let mut reader = Reader::from_str(text);
    let mut patches = vec![];
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Eof => break,
            Event::Start(tag) | Event::Empty(tag) => {
                let element = tag.local_name();
                for attr in tag.attributes() {
                    let a = attr.map_err(|_| invalid())?;
                    let key = a.key.as_ref();
                    let rel = element.as_ref() == "Relationship" && key == "Type";
                    if !(key == "xmlns"
                        || key.starts_with("xmlns:")
                        || rel
                        || element.as_ref() == "graphicData" && key == "uri")
                    {
                        continue;
                    }
                    let Cow::Borrowed(value) = a.value else {
                        return Err(invalid());
                    };
                    for &(normal, original) in SPACES {
                        let (from, to) = if strict {
                            (normal, original)
                        } else {
                            (original, normal)
                        };
                        if let Some(tail) = value.strip_prefix(from)
                            && (tail.is_empty() || rel && tail.starts_with('/'))
                        {
                            // from_str 的属性值借自原文，只换这段 URI，避免碰到正文、批注或外链里的同名字符串。
                            let start = value.as_ptr() as usize - text.as_ptr() as usize;
                            patches.push((start..start + from.len(), to.to_owned()));
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if patches.is_empty() {
        Ok(bytes)
    } else {
        Ok(super::patch::patch(text, patches).into_bytes())
    }
}
