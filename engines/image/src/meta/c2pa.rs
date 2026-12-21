//! 只认内容凭证的 JUMBF 容器；重组 APP11，不解析签名。

use crate::limits::MAX_METADATA_BYTES;
use crate::sniff::Format;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub at: &'static str,
    pub boxes: Vec<(u16, Vec<u8>)>,
    pub bytes: usize,
    pub movable: bool,
}

impl Credential {
    pub fn report(&self) -> Value {
        json!({"at":self.at, "bytes":self.bytes, "movable":self.movable, "verified":false})
    }
}

pub fn header(b: &[u8]) -> Option<(usize, usize)> {
    let len = u32::from_be_bytes(b.get(..4)?.try_into().ok()?);
    if len == 1 {
        let size = usize::try_from(u64::from_be_bytes(b.get(8..16)?.try_into().ok()?)).ok()?;
        (size >= 16).then_some((16, size))
    } else {
        (len >= 8).then_some((8, len as usize))
    }
}

fn has_label(b: &[u8]) -> bool {
    let Some((h, _)) = header(b) else {
        return false;
    };
    if b.get(4..8) != Some(b"jumb") {
        return false;
    }
    let Some(desc) = b.get(h..) else {
        return false;
    };
    let Some((dh, ds)) = header(desc) else {
        return false;
    };
    desc.get(4..8) == Some(b"jumd")
        && desc
            .get(dh..ds)
            .is_some_and(|d| d.get(17..).is_some_and(|s| s.starts_with(b"c2pa\0")))
}

fn is_c2pa(b: &[u8]) -> bool {
    header(b).is_some_and(|(_, n)| n == b.len()) && has_label(b)
}

pub fn extract(
    format: Format,
    chunks: &[&[u8]],
    whole: &[u8],
    notes: &mut Vec<String>,
    rejected: &mut Vec<Vec<u8>>,
) -> Option<Credential> {
    let mut boxes = Vec::new();
    let mut missing = 0usize;
    let at = match format {
        Format::Jpeg => {
            let mut groups = BTreeMap::<u16, Vec<(u32, &[u8])>>::new();
            for chunk in chunks {
                if chunk.len() < 16 || !chunk.starts_with(b"JP") {
                    notes.push("APP11 不完整".into());
                    rejected.push(chunk.to_vec());
                    continue;
                }
                let en = u16::from_be_bytes([chunk[2], chunk[3]]);
                let z = u32::from_be_bytes(chunk[4..8].try_into().ok()?);
                groups.entry(en).or_default().push((z, &chunk[8..]));
            }
            for (en, mut group) in groups {
                group.sort_by_key(|(z, _)| *z);
                let first = group.first()?.1;
                let reject = |rejected: &mut Vec<Vec<u8>>| {
                    rejected.push(group.iter().flat_map(|(_, b)| b.iter().copied()).collect());
                };
                let Some((h, total)) = header(first) else {
                    notes.push("APP11 盒头不完整".into());
                    reject(rejected);
                    continue;
                };
                if total > MAX_METADATA_BYTES {
                    if has_label(first) {
                        missing = missing.saturating_add(total);
                    }
                    notes.push("C2PA 超过 16 MB，没读".into());
                    reject(rejected);
                    continue;
                }
                let Some(head) = first.get(..h) else {
                    continue;
                };
                let mut data = head.to_vec();
                let mut valid = true;
                for (i, (z, bytes)) in group.iter().enumerate() {
                    if *z as usize != i + 1
                        || bytes.get(..h) != Some(head)
                        || data.len() + bytes.len() - h > total
                    {
                        valid = false;
                        break;
                    }
                    data.extend_from_slice(&bytes[h..]);
                }
                if valid && data.len() == total {
                    if is_c2pa(&data) {
                        boxes.push((en, data));
                    } else {
                        rejected.push(data);
                    }
                } else {
                    if has_label(first) {
                        missing = missing.saturating_add(total);
                    }
                    notes.push("APP11 分段不完整".into());
                    reject(rejected);
                }
            }
            "APP11"
        }
        Format::Png | Format::Webp | Format::Heic | Format::Avif => {
            for chunk in chunks {
                let data = if matches!(format, Format::Heic | Format::Avif) {
                    chunk
                        .get(20..)
                        .and_then(|b| b.iter().position(|&c| c == 0).and_then(|i| b.get(i + 9..)))
                } else {
                    Some(*chunk)
                };
                match data {
                    Some(d) if d.len() > MAX_METADATA_BYTES => {
                        if has_label(d) {
                            missing = missing.saturating_add(d.len());
                        }
                        notes.push("C2PA 超过 16 MB，没读".into())
                    }
                    Some(d) if is_c2pa(d) => boxes.push((0, d.to_vec())),
                    _ => {
                        notes.push("C2PA 结构不完整".into());
                        rejected.push(chunk.to_vec());
                    }
                }
            }
            match format {
                Format::Png => "caBX",
                Format::Webp => "C2PA",
                _ => "uuid",
            }
        }
        _ => {
            let size = whole.windows(4).enumerate().find_map(|(i, w)| {
                if w != b"jumb" {
                    return None;
                }
                let rest = whole.get(i.checked_sub(4)?..)?;
                let (_, n) = header(rest)?;
                let unit = rest.get(..n)?;
                is_c2pa(unit).then_some(n)
            })?;
            return Some(Credential {
                at: "JUMBF",
                boxes,
                bytes: size,
                movable: false,
            });
        }
    };
    if boxes.is_empty() && missing == 0 {
        return None;
    }
    let bytes = boxes
        .iter()
        .map(|(_, b)| b.len())
        .sum::<usize>()
        .saturating_add(missing);
    Some(Credential {
        at,
        boxes,
        bytes,
        movable: format == Format::Jpeg && missing == 0,
    })
}
