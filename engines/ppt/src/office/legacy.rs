use crate::{Error, Result};

// CFB 目录与 Current User 流。普通流、迷你流同样按 FAT 取，链长受文件大小限制。
pub(crate) fn ppt_locked(bytes: &[u8]) -> Result<bool> {
    let bad = || Error::Damaged("旧格式的复合文档无法读取".into());
    let u16_at = |b: &[u8], i: usize| {
        b.get(i..i + 2)
            .and_then(|s| s.try_into().ok())
            .map(u16::from_le_bytes)
    };
    let u32_at = |b: &[u8], i: usize| {
        b.get(i..i + 4)
            .and_then(|s| s.try_into().ok())
            .map(u32::from_le_bytes)
    };
    let get = |i| u32_at(bytes, i).ok_or_else(bad);
    let shift = u16_at(bytes, 30).ok_or_else(bad)?;
    if !matches!(shift, 9 | 12) {
        return Err(bad());
    }
    let size = 1usize << shift;
    let sector = |n: u32| {
        let start = (n as usize).checked_add(1)?.checked_mul(size)?;
        bytes.get(start..start.checked_add(size)?)
    };
    let count = bytes.len() / size;
    let mut fat_ids: Vec<_> = (0..109)
        .filter_map(|i| get(76 + i * 4).ok())
        .filter(|&n| n < 0xffff_fffa)
        .collect();
    let mut dif = get(68)?;
    let dif_count = get(72)? as usize;
    if dif_count > count {
        return Err(bad());
    }
    let mut seen = std::collections::HashSet::new();
    for _ in 0..dif_count {
        if !seen.insert(dif) {
            return Err(bad());
        }
        let b = sector(dif).ok_or_else(bad)?;
        fat_ids.extend(
            b[..size - 4]
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes)
                .filter(|&n| n < 0xffff_fffa),
        );
        dif = u32_at(b, size - 4).ok_or_else(bad)?;
    }
    let fat_count = get(44)? as usize;
    if fat_count > count || fat_count > fat_ids.len() {
        return Err(bad());
    }
    let mut fat = Vec::new();
    for &n in &fat_ids[..fat_count] {
        fat.extend(
            sector(n)
                .ok_or_else(bad)?
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes),
        );
    }
    let dir = chain(get(48)?, &fat, &sector, bytes.len())?;
    let mut current = None;
    let mut root = None;
    for entry in dir.as_chunks::<128>().0 {
        let len = u16_at(entry, 64).unwrap_or(0) as usize;
        if !(2..=64).contains(&len) || !len.is_multiple_of(2) {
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
        if entry[66] == 2 && name == "EncryptedSummary" {
            return Ok(true);
        }
        let start = u32_at(entry, 116).ok_or_else(bad)?;
        let len = u32_at(entry, 120).ok_or_else(bad)? as usize;
        if entry[66] == 5 {
            root = Some(start);
        }
        if entry[66] == 2 && name == "Current User" {
            current = Some((start, len));
        }
    }
    let Some((start, len)) = current else {
        return Err(bad());
    };
    if len < 16 {
        return Err(bad());
    }
    let stream = if len >= 4096 {
        chain(start, &fat, &sector, bytes.len())?
    } else {
        let mini = chain(get(60)?, &fat, &sector, bytes.len())?;
        let table: Vec<_> = mini
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        let storage = chain(root.ok_or_else(bad)?, &fat, &sector, bytes.len())?;
        let part = |n: u32| {
            let at = (n as usize).checked_mul(64)?;
            storage.get(at..at.checked_add(64)?)
        };
        chain(start, &table, &part, bytes.len())?
    };
    match u32_at(&stream, 12) {
        Some(0xF3D1C4DF) => Ok(true),
        Some(0xE391C05F) => Ok(false),
        _ => Err(bad()),
    }
}

fn chain<'a>(
    mut n: u32,
    table: &[u32],
    part: &dyn Fn(u32) -> Option<&'a [u8]>,
    limit: usize,
) -> Result<Vec<u8>> {
    let bad = || Error::Damaged("旧格式的复合文档无法读取".into());
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while n != 0xffff_fffe {
        if !seen.insert(n) {
            return Err(bad());
        }
        let chunk = part(n).ok_or_else(bad)?;
        if out.len().saturating_add(chunk.len()) > limit {
            return Err(bad());
        }
        out.extend_from_slice(chunk);
        n = *table.get(n as usize).ok_or_else(bad)?;
    }
    Ok(out)
}
