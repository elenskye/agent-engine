//! 原图里有没有插进文档前要去掉的（位置、序列号……），只看不改：没有就原字节交回（设计稿 §9）。
//! 去的规则是 `strip_location`（`write.rs`、`exif.rs`、`xmp.rs`）；写出后的核对在 `crate::verify`，另一套读法。

use super::write::{EXT_HEAD, XMP_HEAD};
use super::{Extracted, exif, extract, xmp};
use crate::sniff::Probe;

/// 要去掉的有哪几类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Private {
    /// 经纬度、城市这些。
    pub location: bool,
    /// 机身、镜头序列号，机主名。
    pub serial: bool,
    /// 说不准有没有的：厂商私有块、读不懂的 EXIF / XMP、附加图像。
    pub other: bool,
}

impl Private {
    pub fn any(self) -> bool {
        self.location || self.serial || self.other
    }

    pub fn add(&mut self, more: Self) {
        self.location |= more.location;
        self.serial |= more.serial;
        self.other |= more.other;
    }

    /// 去掉了什么；说不准的只在没有别的可说时说。
    pub fn name(self) -> Option<&'static str> {
        match (self.location, self.serial, self.other) {
            (true, true, _) => Some("拍摄位置和设备序列号"),
            (true, false, _) => Some("拍摄位置"),
            (false, true, _) => Some("设备序列号"),
            (false, false, true) => Some("厂商私有信息（可能带位置、序列号）"),
            _ => None,
        }
    }
}

pub(crate) fn find(bytes: &[u8], probe: &Probe, extracted: &Extracted) -> Private {
    let mut out = Private::default();
    let mut main = None;
    if let Some(data) = &extracted.exif {
        main = Some(data.as_slice());
        match ::exif::Reader::new().read_raw(data.clone()) {
            Ok(e) => out.add(exif::private(&e)),
            Err(_) => out.other = true,
        }
    }
    for xml in extracted.xmp.iter().chain(&extracted.embedded_xmp) {
        match xmp::private(xml) {
            Ok(found) => out.add(found),
            Err(_) => out.other = true,
        }
    }
    let b = &probe.blocks;
    out.other |= extracted.invalid_embedded_xmp
        || extracted.unreadable.iter().any(|name| {
            ["EXIF", "XMP", "HEIF", "元数据所在容器"]
                .iter()
                .any(|head| name.starts_with(head))
        });
    for joined in extract::extended_xmp(bytes, probe) {
        out.add(match joined {
            Ok(raw) => packet(&raw),
            Err(_) => UNSURE,
        });
    }
    for block in &extracted.text {
        if extract::location_key(&block.key) {
            let key = block.key.to_ascii_lowercase();
            if key.contains("serial") || key.contains("owner") {
                out.serial = true;
            } else if key.starts_with("raw profile") {
                out.other = true;
            } else {
                out.location = true;
            }
        }
    }
    for data in &extracted.app13 {
        match iptc_place(data) {
            Some(place) => out.location |= place,
            None => out.other = true,
        }
    }
    // 主 EXIF 以外的（附加图像、没认出来的块里的）：能读就看，读不了算说不准
    for at in positions(bytes, b"Exif\0\0") {
        let raw = &bytes[at + 6..];
        if main.is_some_and(|m| raw.starts_with(m)) {
            continue;
        }
        if !matches!(raw.get(..4), Some(b"II*\0" | b"MM\0*")) {
            continue;
        }
        let raw = &raw[..raw.len().min(MAX_EXIF)];
        match ::exif::Reader::new().read_raw(raw.to_vec()) {
            Ok(e) => out.add(exif::private(&e)),
            Err(_) => out.other = true,
        }
        for raw in exif::embedded_xmp(raw).unwrap_or_default() {
            out.add(packet(&raw));
        }
    }
    // XMP 也一样；凭证改不得，里面的不看
    let known = |at: usize| {
        let mut ranges = b.xmp.iter().chain(&b.extended_xmp_ranges).chain(&b.c2pa);
        ranges.any(|r| r.start <= at && at < r.end)
    };
    for at in positions(bytes, XMP_HEAD) {
        let start = at + XMP_HEAD.len();
        if known(at) || known(start) {
            continue;
        }
        // 前面是 JPEG 的段头：FF E1 和两个字节的段长
        let body = at.checked_sub(4).and_then(|segment| {
            let len = match bytes[segment..at] {
                [0xff, 0xe1, hi, lo] => usize::from(u16::from_be_bytes([hi, lo])),
                _ => return None,
            };
            bytes.get(start..at - 2 + len)
        });
        out.add(body.map_or(UNSURE, packet));
    }
    out.other |= positions(bytes, EXT_HEAD).any(|at| !known(at) && !known(at + EXT_HEAD.len()));
    out
}

const UNSURE: Private = Private {
    location: false,
    serial: false,
    other: true,
};

/// 一份 XMP 里有哪几类；解析不了的说不准。
fn packet(raw: &[u8]) -> Private {
    xmp::packet(raw)
        .and_then(|xml| xmp::private(xml).ok())
        .unwrap_or(UNSURE)
}

/// JPEG 里一份 EXIF 最多这么长（段长两个字节）。
const MAX_EXIF: usize = 65_535;

/// 每一处 `needle` 的起点。
fn positions<'a>(bytes: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let first = needle[0];
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(i) = bytes.get(from..)?.iter().position(|&c| c == first) {
            let at = from + i;
            from = at + 1;
            if bytes[at..].starts_with(needle) {
                return Some(at);
            }
        }
        None
    })
}

/// Photoshop 资源里的 IPTC 有没有写地点（2:26 / 27 内容地点、2:90 城市、2:92 地点、2:95 省、2:100 / 101 国家）。
/// 段拆开了、读不通、另带一份 EXIF 或 XMP 的说不准，交 `None`。
fn iptc_place(data: &[u8]) -> Option<bool> {
    let mut rest = data.strip_prefix(b"Photoshop 3.0\0")?;
    let mut place = false;
    while rest.len() >= 12 {
        if !rest.starts_with(b"8BIM") {
            return None;
        }
        let id = u16::from_be_bytes([rest[4], rest[5]]);
        // 名字连长度那一位凑成偶数
        let start = 10 + ((usize::from(rest[6]) + 2) & !1);
        let size = rest.get(start - 4..start)?;
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let body = rest.get(start..start.checked_add(size)?)?;
        match id {
            0x0404 => place |= iptc_records(body)?,
            0x0422..=0x0424 => return None,
            _ => {}
        }
        rest = rest.get(start + size + size % 2..).unwrap_or(&[]);
    }
    rest.iter().all(|&b| b == 0).then_some(place)
}

fn iptc_records(mut b: &[u8]) -> Option<bool> {
    let mut place = false;
    while let [0x1c, record, set, hi, lo, rest @ ..] = b {
        let size = usize::from(u16::from_be_bytes([*hi, *lo]));
        place |= *record == 2 && matches!(set, 26 | 27 | 90 | 92 | 95 | 100 | 101) && size > 0;
        b = rest.get(size..)?;
    }
    Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app13_counts_only_when_it_names_a_place() {
        let block = |set: u8| {
            let mut b = b"Photoshop 3.0\08BIM\x03\xed\0\0\0\0\0\x03abc\0".to_vec();
            b.extend_from_slice(b"8BIM\x04\x04\0\0\0\0\0\x08\x1c\x02");
            b.push(set);
            b.extend_from_slice(b"\0\x03abc");
            b
        };
        assert_eq!(iptc_place(&block(90)), Some(true));
        assert_eq!(iptc_place(&block(120)), Some(false));
        // 拆成几段的、不认得的说不准
        assert_eq!(iptc_place(&block(120)[..36]), None);
        assert_eq!(iptc_place(b"IPTC"), None);
    }
}
