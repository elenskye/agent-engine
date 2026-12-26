use crate::{BibliographicValue, Bibliography};
use objc2::AnyThread;
use objc2_foundation::{NSData, NSString, NSXMLDocument, NSXMLNodeOptions};

impl super::Pdf {
    pub(crate) fn bibliography(&self) -> Bibliography {
        let mut data = Bibliography::default();
        // SAFETY: 文档在所属线程读取。
        if unsafe { self.native().isEncrypted() } {
            return data;
        }
        if let Ok(doc) = self.objects() {
            if let Some(stream) = doc
                .catalog()
                .ok()
                .and_then(|root| root.get_deref(b"Metadata", &doc).ok())
                .and_then(|obj| obj.as_stream().ok())
                && let Some(bytes) = metadata(stream)
            {
                data.xmp(&bytes);
            }
            data.info(&doc);
        }
        data
    }
}

impl Bibliography {
    fn info(&mut self, doc: &lopdf::Document) {
        let Some(info) = doc
            .trailer
            .get_deref(b"Info", doc)
            .ok()
            .and_then(|v| v.as_dict().ok())
        else {
            return;
        };
        for (key, _) in info.iter() {
            let Ok(obj) = info.get_deref(key, doc) else {
                continue;
            };
            let key = String::from_utf8_lossy(key);
            for item in obj
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(obj))
            {
                if let Ok(value) = lopdf::decode_text_string(item) {
                    self.add("Info", &key, &value);
                }
            }
        }
    }

    fn xmp(&mut self, bytes: &[u8]) {
        if bytes.len() > 1_048_576
            || bytes.contains(&0)
            || bytes.windows(9).any(|w| w == b"<!DOCTYPE")
            || bytes.windows(8).any(|w| w == b"<!ENTITY")
        {
            return;
        }
        let Ok(xml) = NSXMLDocument::initWithData_options_error(
            NSXMLDocument::alloc(),
            &NSData::with_bytes(bytes),
            NSXMLNodeOptions::NodeLoadExternalEntitiesNever,
        ) else {
            return;
        };
        let path = NSString::from_str(
            "//*[local-name()='Description']/* | //*[local-name()='Description']/@*",
        );
        let Ok(nodes) = xml.nodesForXPath_error(&path) else {
            return;
        };
        for node in nodes.iter() {
            let Some(key) = node.localName() else {
                continue;
            };
            let uri = node.URI().map(|v| v.to_string()).unwrap_or_default();
            let source = match uri.as_str() {
                "http://purl.org/dc/elements/1.1/" => "dc",
                "http://ns.adobe.com/pdf/1.3/" => "pdf",
                "http://ns.adobe.com/xap/1.0/" => "xmp",
                s if s.starts_with("http://prismstandard.org/namespaces/basic/") => "prism",
                s if s.contains("crossmark") || s.contains("crossref.org/") => "crossmark",
                _ => continue,
            };
            let key = key.to_string();
            let Ok(items) =
                node.nodesForXPath_error(&NSString::from_str("./*/*[local-name()='li']"))
            else {
                continue;
            };
            if items.is_empty() {
                if let Some(value) = node.stringValue() {
                    self.add(source, &key, &value.to_string())
                }
            } else {
                for item in items.iter() {
                    if let Some(value) = item.stringValue() {
                        self.add(source, &key, &value.to_string())
                    }
                }
            }
        }
    }

    fn add(&mut self, source: &str, key: &str, value: &str) {
        let value = value.trim_start_matches('\u{feff}').trim();
        let field = key.to_ascii_lowercase();
        let list = match field.as_str() {
            "title" | "articletitle" => &mut self.title,
            "author" | "authors" | "creator" if source != "Info" || field != "creator" => {
                &mut self.authors
            }
            "doi" | "crossmarkdoi" | "crossmark_doi" | "crossmarkdoimajorversion" => &mut self.doi,
            "identifier"
                if value.starts_with("10.")
                    || value.starts_with("doi:")
                    || value.contains("doi.org/") =>
            {
                &mut self.doi
            }
            "date" | "publicationdate" | "coverdate" | "year" | "createdate" | "creationdate"
            | "modifydate" | "moddate" | "metadatadate" => &mut self.date,
            "publicationname" | "journalname" | "journal" | "journaltitle" | "sourcetitle" => {
                &mut self.journal
            }
            "volume" => &mut self.volume,
            "issue" | "issueidentifier" | "number" | "issuenumber" => &mut self.issue,
            "pagerange" | "pages" => &mut self.pages,
            "startingpage" | "firstpage" => &mut self.start_page,
            "endingpage" | "lastpage" => &mut self.end_page,
            _ => return,
        };
        for part in value.split(|c| {
            source == "Info" && field == "author" && matches!(c, ';' | '；' | '、' | '\n')
        }) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let lower = part.to_lowercase();
            list.push(BibliographicValue {
                value: part.into(),
                source: format!("{source}:{key}"),
                suspect: matches!(
                    lower.as_str(),
                    "untitled"
                        | "unknown"
                        | "anonymous"
                        | "无标题"
                        | "未命名"
                        | "n/a"
                        | "none"
                        | "title"
                        | "author"
                ) || lower.starts_with("microsoft word -")
                    || lower.starts_with("untitled ")
                    || lower.ends_with(".pdf")
                    || lower.ends_with(".doc")
                    || lower.ends_with(".docx"),
            });
        }
    }
}
// 系统 zlib 只写给定的缓冲区。多层过滤和预测编码不走不限长的解码器。
fn metadata(stream: &lopdf::Stream) -> Option<Vec<u8>> {
    const LIMIT: usize = 1_048_576;
    if stream.content.len() > LIMIT {
        return None;
    }
    if !stream.dict.has(b"Filter") {
        return Some(stream.content.clone());
    }
    let filters = stream.filters().ok()?;
    if filters.len() != 1 || filters[0] != b"FlateDecode" || stream.dict.has(b"DecodeParms") {
        return None;
    }
    #[link(name = "z")]
    unsafe extern "C" {
        fn uncompress(dest: *mut u8, len: *mut usize, src: *const u8, size: usize) -> i32;
    }
    let mut bytes = vec![0; LIMIT];
    let mut len = bytes.len();
    // SAFETY: macOS 的 uLong 与 usize 同宽。两个缓冲区互不重叠，长度各自照实传入。
    let status = unsafe {
        uncompress(
            bytes.as_mut_ptr(),
            &mut len,
            stream.content.as_ptr(),
            stream.content.len(),
        )
    };
    if status != 0 {
        return None;
    }
    bytes.truncate(len);
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_sources() {
        let mut doc = lopdf::Document::new();
        doc.trailer.set("Info",lopdf::dictionary!{"Title"=>lopdf::Object::string_literal(b"\xFE\xFF\x4E\x2D"), "Author"=>lopdf::Object::string_literal(b"A; B"),"DOI"=>lopdf::Object::string_literal(b"\xef\xbb\xbf10.1/a")});
        let mut data = Bibliography::default();
        data.xmp(br#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:prism="http://prismstandard.org/namespaces/basic/2.0/" prism:volume="7"><dc:title>Untitled</dc:title><dc:creator><rdf:Seq><rdf:li>X</rdf:li><rdf:li>Y</rdf:li></rdf:Seq></dc:creator></rdf:Description>"#);
        data.info(&doc);
        assert!(data.title[0].suspect);
        assert_eq!(data.title[1].value, "中");
        assert_eq!(data.authors.len(), 4);
        assert_eq!(data.doi[0].value, "10.1/a");
        assert_eq!(data.volume[0].value, "7");
        data.xmp(b"<!DOCTYPE x [<!ENTITY x 'abc'>]><x>&x;</x>");
        data.xmp(b"<broken>");
    }
    #[test]
    fn expanded_xmp() {
        let mut s = lopdf::Stream::new(lopdf::Dictionary::new(), vec![1; 1_048_577]);
        s.compress().unwrap();
        assert!(s.content.len() < 1024 * 4);
        assert!(metadata(&s).is_none());
        let mut valid = lopdf::Stream::new(lopdf::Dictionary::new(), vec![1; 1_048_576]);
        valid.compress().unwrap();
        assert_eq!(metadata(&valid).unwrap().len(), 1_048_576);
        valid.dict.set(
            "Filter",
            vec![lopdf::Object::Name(b"FlateDecode".to_vec()); 2],
        );
        assert!(metadata(&valid).is_none());
    }
}
