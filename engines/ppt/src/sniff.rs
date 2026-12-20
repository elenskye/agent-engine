use crate::{Error, Result};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Pptx,
    Pptm,
    Potx,
    Potm,
    Ppsx,
    Ppsm,
    Ppt,
    Keynote,
}
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pptx => ".pptx",
            Self::Pptm => ".pptm",
            Self::Potx => ".potx",
            Self::Potm => ".potm",
            Self::Ppsx => ".ppsx",
            Self::Ppsm => ".ppsm",
            Self::Ppt => ".ppt",
            Self::Keynote => ".key",
        }
    }
    pub(crate) fn content_type(ty: &str) -> Option<Self> {
        Some(match ty {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml" => {
                Self::Pptx
            }
            "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml" => Self::Pptm,
            "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml" => {
                Self::Potx
            }
            "application/vnd.ms-powerpoint.template.macroEnabled.main+xml" => Self::Potm,
            "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml" => {
                Self::Ppsx
            }
            "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml" => Self::Ppsm,
            _ => return None,
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OldFormat {
    Ppt,
    Keynote,
}
impl OldFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ppt => ".ppt",
            Self::Keynote => ".key",
        }
    }
}
pub(crate) fn zip_header(bytes: &[u8]) -> Result<()> {
    if bytes.starts_with(b"PK") {
        return Ok(());
    }
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        return ole_format(bytes);
    }
    Err(Error::NotPptx)
}

// 只认 CFB 目录扇区里的流名；正文里也可能出现同样的 UTF-16 字串。
fn ole_format(bytes: &[u8]) -> Result<()> {
    let bad = || Error::Damaged("旧格式的复合文档无法读取".into());
    let u32_at = |b: &[u8], at: usize| {
        b.get(at..at + 4)
            .and_then(|s| s.try_into().ok())
            .map(u32::from_le_bytes)
    };
    let get = |at| u32_at(bytes, at).ok_or_else(bad);
    let shift = u16::from_le_bytes(
        bytes
            .get(30..32)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?,
    );
    if !matches!(shift, 9 | 12) {
        return Err(bad());
    }
    let size = 1usize << shift;
    let count = bytes.len() / size;
    let sector = |n: u32| {
        let at = (n as usize).checked_add(1)?.checked_mul(size)?;
        bytes.get(at..at.checked_add(size)?)
    };
    let fat_count = get(44)? as usize;
    let dif_count = get(72)? as usize;
    if fat_count > count || dif_count > count {
        return Err(bad());
    }
    let mut fat: Vec<_> = (0..109)
        .filter_map(|i| get(76 + i * 4).ok())
        .filter(|&n| n < 0xffff_fffa)
        .take(fat_count)
        .collect();
    let mut dif = get(68)?;
    for _ in 0..dif_count {
        if fat.len() == fat_count {
            break;
        }
        let data = sector(dif).ok_or_else(bad)?;
        fat.extend(
            data[..size - 4]
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes)
                .filter(|&n| n < 0xffff_fffa)
                .take(fat_count - fat.len()),
        );
        dif = u32_at(data, size - 4).ok_or_else(bad)?;
    }
    if fat.len() != fat_count {
        return Err(bad());
    }
    let mut dir = get(48)?;
    let mut ppt = false;
    let mut locked = false;
    let mut seen = std::collections::HashSet::new();
    while dir != 0xffff_fffe {
        if !seen.insert(dir) {
            return Err(bad());
        }
        for entry in sector(dir).ok_or_else(bad)?.as_chunks::<128>().0 {
            let len = u16::from_le_bytes([entry[64], entry[65]]) as usize;
            if entry[66] != 2
                || !(2..=64).contains(&len)
                || !len.is_multiple_of(2)
                || entry[len - 2..len] != [0, 0]
            {
                continue;
            }
            let name = String::from_utf16_lossy(
                &entry[..len - 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            );
            ppt |= name.eq_ignore_ascii_case("PowerPoint Document");
            locked |= name.eq_ignore_ascii_case("EncryptedPackage");
        }
        let i = dir as usize;
        let fat_sector = sector(*fat.get(i / (size / 4)).ok_or_else(bad)?).ok_or_else(bad)?;
        dir = u32_at(fat_sector, (i % (size / 4)) * 4).ok_or_else(bad)?;
    }
    if locked {
        Err(Error::Locked)
    } else if ppt {
        Err(Error::OldFormat(OldFormat::Ppt))
    } else {
        Err(Error::NotPptx)
    }
}
