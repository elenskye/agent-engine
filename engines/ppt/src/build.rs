//! 从头写一个演示文稿包：样本和自带的默认模板用。部件的先后、ZIP 的时间都固定，同样的内容逐字节一样。
use std::collections::BTreeMap;
use std::io::{Cursor, Write};

pub(crate) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const CT: &str = "application/vnd.openxmlformats-officedocument";
pub(crate) const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
pub(crate) const MAP: &str = r#"bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink""#;
pub(crate) const OVR: &str = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";
pub(crate) const GEOM: &str = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
pub(crate) const TABLE_STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
pub(crate) type Rect = [i32; 4];

pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Default)]
pub(crate) struct Package {
    parts: BTreeMap<String, (String, Vec<u8>)>,
    rels: BTreeMap<String, Vec<String>>,
}

impl Package {
    pub fn xml(&mut self, path: &str, ct: &str, xml: String) {
        self.binary(
            path,
            ct,
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{xml}")
                .into_bytes(),
        );
    }

    pub fn binary(&mut self, path: &str, ct: &str, bytes: Vec<u8>) {
        assert!(self.parts.insert(path.into(), (ct.into(), bytes)).is_none());
    }

    pub fn ppt(&mut self, path: &str, kind: &str, xml: String) {
        self.xml(path, &format!("{CT}.presentationml.{kind}+xml"), xml);
    }

    pub fn rel(&mut self, source: &str, id: &str, kind: &str, target: &str) {
        let ty = if kind.contains("://") {
            kind.to_owned()
        } else {
            format!("{R}/{kind}")
        };
        self.relationship(source, id, &ty, target, false);
    }

    pub fn relationship(&mut self, source: &str, id: &str, ty: &str, target: &str, external: bool) {
        let mode = if external {
            r#" TargetMode="External""#
        } else {
            ""
        };
        self.rels.entry(source.into()).or_default().push(format!(
            r#"<Relationship Id="{id}" Type="{ty}" Target="{}"{mode}/>"#,
            esc(target)
        ));
    }

    pub fn finish(self, strict: bool) -> Vec<u8> {
        let mut types = format!(
            r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#
        );
        let mut parts = BTreeMap::new();
        for (path, (ct, bytes)) in self.parts {
            types.push_str(&format!(
                r#"<Override PartName="/{path}" ContentType="{ct}"/>"#
            ));
            parts.insert(path, bytes);
        }
        types.push_str("</Types>");
        parts.insert("[Content_Types].xml".into(), types.into_bytes());
        for (source, rels) in self.rels {
            let path = if source.is_empty() {
                "_rels/.rels".to_owned()
            } else if let Some((dir, name)) = source.rsplit_once('/') {
                format!("{dir}/_rels/{name}.rels")
            } else {
                format!("_rels/{source}.rels")
            };
            parts.insert(
                path,
                format!(
                    r#"<Relationships xmlns="{PKG}/relationships">{}</Relationships>"#,
                    rels.concat()
                )
                .into_bytes(),
            );
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .last_modified_time(zip::DateTime::default())
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, mut data) in parts {
            if strict && (name.ends_with(".xml") || name.ends_with(".rels")) {
                data = String::from_utf8(data)
                    .unwrap()
                    .replace(
                        "http://schemas.openxmlformats.org/drawingml/2006/",
                        "http://purl.oclc.org/ooxml/drawingml/",
                    )
                    .replace(P, "http://purl.oclc.org/ooxml/presentationml/main")
                    .replace(R, "http://purl.oclc.org/ooxml/officeDocument/relationships")
                    .replace(
                        "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes",
                        "http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes",
                    )
                    .replace(
                        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
                        "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
                    )
                    .into_bytes();
            }
            zip.start_file(name, opts).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
}

pub(crate) fn root(tag: &str, attrs: &str, inner: &str) -> String {
    format!(r#"<p:{tag} xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"{attrs}>{inner}</p:{tag}>"#)
}

pub(crate) fn transform(tag: &str, [x, y, w, h]: Rect) -> String {
    format!(
        r#"<{tag}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{tag}>"#,
        x * 9525,
        y * 9525,
        w * 9525,
        h * 9525
    )
}

pub(crate) fn run(text: &str) -> String {
    format!(
        r#"<a:r><a:rPr lang="zh-CN"/><a:t>{}</a:t></a:r>"#,
        esc(text)
    )
}

pub(crate) fn tree(shapes: &str) -> String {
    format!(
        r#"<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree>"#
    )
}

/// 最小的 PNG，像素数据不压缩。`kind` 是位深和颜色类型，`rows` 是一行行带滤波字节的像素，不能超过 65 535 字节。
pub(crate) fn png(
    [width, height]: [u32; 2],
    kind: [u8; 2],
    palette: &[[u8; 3]],
    rows: &[u8],
) -> Vec<u8> {
    let len = u16::try_from(rows.len()).expect("一个不压缩的块放得下");
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend(len.to_le_bytes());
    zlib.extend((!len).to_le_bytes());
    zlib.extend(rows);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in rows {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend([kind[0], kind[1], 0, 0, 0]);
    let palette = palette.as_flattened();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [
        (b"IHDR", header.as_slice()),
        (b"PLTE", palette),
        (b"IDAT", &zlib),
        (b"IEND", &[]),
    ] {
        if name == b"PLTE" && data.is_empty() {
            continue;
        }
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(name);
        out.extend(data);
        let mut crc = !0u32;
        for byte in name.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    out
}
