//! EXIF 原地编辑：保留偏移，抽掉的条目、外部值及缩略图清零。TIFF 文件改用小写出器。

use crate::Error;
use std::ops::Range;

const SIZES: [usize; 14] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8, 4];

fn bad() -> Error {
    Error::MetadataUnsupported("EXIF 结构无法编辑".into())
}

#[derive(Clone)]
struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    at: usize,
    value: Range<usize>,
}

struct Tiff {
    bytes: Vec<u8>,
    le: bool,
}

impl Tiff {
    fn new(bytes: &[u8]) -> Result<Self, Error> {
        let le = match bytes.get(..4) {
            Some(b"II*\0") => true,
            Some(b"MM\0*") => false,
            _ => return Err(bad()),
        };
        Ok(Self {
            bytes: bytes.to_vec(),
            le,
        })
    }

    fn u16(&self, a: usize) -> Result<u16, Error> {
        let b = self
            .bytes
            .get(a..a.checked_add(2).ok_or_else(bad)?)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?;
        Ok(if self.le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }
    fn u32(&self, a: usize) -> Result<u32, Error> {
        let b = self
            .bytes
            .get(a..a.checked_add(4).ok_or_else(bad)?)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?;
        Ok(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
    fn u16_bytes(&self, n: u16) -> [u8; 2] {
        if self.le {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    }
    fn u32_bytes(&self, n: u32) -> [u8; 4] {
        if self.le {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    }
    fn put16(&mut self, a: usize, n: u16) {
        let v = self.u16_bytes(n);
        self.bytes[a..a + 2].copy_from_slice(&v);
    }
    fn put32(&mut self, a: usize, n: u32) {
        let v = self.u32_bytes(n);
        self.bytes[a..a + 4].copy_from_slice(&v);
    }

    fn ifd(&self, at: usize) -> Result<(Vec<Entry>, u32), Error> {
        if at < 8 {
            return Err(bad());
        }
        let n = usize::from(self.u16(at)?);
        let end = at.checked_add(2 + n * 12).ok_or_else(bad)?;
        let next = self.u32(end)?;
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let a = at + 2 + i * 12;
            let typ = self.u16(a + 2)?;
            let count = self.u32(a + 4)?;
            let len = SIZES
                .get(typ as usize)
                .filter(|&&s| s != 0)
                .ok_or_else(bad)?
                .checked_mul(count as usize)
                .ok_or_else(bad)?;
            let v = if len <= 4 {
                a + 8
            } else {
                self.u32(a + 8)? as usize
            };
            let r = v..v.checked_add(len).ok_or_else(bad)?;
            if r.end > self.bytes.len() {
                return Err(bad());
            }
            entries.push(Entry {
                tag: self.u16(a)?,
                typ,
                count,
                at: a,
                value: r,
            });
        }
        Ok((entries, next))
    }

    fn uints(&self, e: &Entry) -> Result<Vec<u32>, Error> {
        match e.typ {
            3 => (0..e.count as usize)
                .map(|i| self.u16(e.value.start + i * 2).map(u32::from))
                .collect(),
            4 => (0..e.count as usize)
                .map(|i| self.u32(e.value.start + i * 4))
                .collect(),
            _ => Err(bad()),
        }
    }
    fn one(&self, e: &Entry) -> Result<u32, Error> {
        if e.count != 1 {
            return Err(bad());
        }
        self.uints(e)?.first().copied().ok_or_else(bad)
    }
    fn set(&mut self, e: &Entry, n: u32) -> Result<(), Error> {
        if e.count != 1 {
            return Err(bad());
        }
        match e.typ {
            3 if n <= u16::MAX as u32 => self.put16(e.value.start, n as u16),
            3 | 4 => {
                self.put16(e.at + 2, 4);
                self.put32(e.at + 8, n);
            }
            _ => return Err(bad()),
        }
        Ok(())
    }

    // 先收齐表、值和缩略图范围，避免原地编辑覆盖仍在使用的字节；交回去位置时必须清零的范围。
    fn validate(&self, strip: bool, drop_xmp: bool) -> Result<Vec<Range<usize>>, Error> {
        let mut pending = vec![(self.u32(4)? as usize, false, false)];
        let mut seen = Vec::new();
        let mut tables: Vec<_> = std::iter::once(0..8).collect();
        let mut values = Vec::new();
        let mut sensitive = Vec::new();
        while let Some((at, erased, thumbnail)) = pending.pop() {
            if seen.contains(&at) || seen.len() >= 8 {
                return Err(bad());
            }
            seen.push(at);
            let (entries, next) = self.ifd(at)?;
            tables.push(at..at + 2 + entries.len() * 12 + 4);
            if strip && erased && !thumbnail {
                sensitive.push(at..at + 2 + entries.len() * 12 + 4);
            }
            for e in &entries {
                let remove = erased
                    || drop_xmp && e.tag == 700
                    || (strip && (e.tag == 0x8825 || private_tag(e.tag)));
                if strip && (erased && !thumbnail || private_tag(e.tag)) && e.value.len() > 4 {
                    sensitive.push(e.value.clone());
                }
                if e.value.len() > 4 {
                    values.push((e.value.clone(), remove));
                }
                if matches!(e.tag, 0x8769 | 0x8825 | 0xa005) {
                    pending.push((self.one(e)? as usize, remove, false));
                }
            }
            if next != 0 {
                pending.push((next as usize, true, true));
            }
            if thumbnail {
                for (offset, length) in [(0x0201, 0x0202), (0x0111, 0x0117), (0x0144, 0x0145)] {
                    match (
                        entries.iter().find(|e| e.tag == offset),
                        entries.iter().find(|e| e.tag == length),
                    ) {
                        (Some(o), Some(l)) => {
                            let offsets = self.uints(o)?;
                            let lengths = self.uints(l)?;
                            if offsets.len() != lengths.len() {
                                return Err(bad());
                            }
                            for (o, l) in offsets.into_iter().zip(lengths) {
                                let end = (o as usize).checked_add(l as usize).ok_or_else(bad)?;
                                if end > self.bytes.len() {
                                    return Err(bad());
                                }
                                values.push((o as usize..end, true));
                            }
                        }
                        (None, None) => {}
                        _ => return Err(bad()),
                    }
                }
            }
        }
        tables.sort_by_key(|r| r.start);
        if tables.windows(2).any(|w| w[0].end > w[1].start) {
            return Err(bad());
        }
        values.sort_by_key(|(r, _)| r.start);
        let (mut kept_end, mut erased_end) = (0, 0);
        for (r, erased) in values {
            if tables.iter().any(|t| r.start < t.end && t.start < r.end)
                || if erased {
                    kept_end > r.start
                } else {
                    erased_end > r.start
                }
            {
                return Err(bad());
            }
            if erased {
                erased_end = erased_end.max(r.end);
            } else {
                kept_end = kept_end.max(r.end);
            }
        }
        Ok(sensitive)
    }

    fn clear_ifd(&mut self, at: usize, thumbnail: bool) -> Result<(), Error> {
        if at == 0 {
            return Ok(());
        }
        let (entries, next) = self.ifd(at)?;
        if next != 0
            || entries
                .iter()
                .any(|e| matches!(e.tag, 0x014a | 0x8769 | 0x8825 | 0xa005))
        {
            return Err(bad());
        }
        if thumbnail {
            for (offset, length) in [(0x0201, 0x0202), (0x0111, 0x0117), (0x0144, 0x0145)] {
                match (
                    entries.iter().find(|e| e.tag == offset),
                    entries.iter().find(|e| e.tag == length),
                ) {
                    (Some(o), Some(l)) => {
                        let offsets = self.uints(o)?;
                        let lengths = self.uints(l)?;
                        if offsets.len() != lengths.len() {
                            return Err(bad());
                        }
                        for (o, l) in offsets.into_iter().zip(lengths) {
                            let end = (o as usize).checked_add(l as usize).ok_or_else(bad)?;
                            self.bytes.get_mut(o as usize..end).ok_or_else(bad)?.fill(0);
                        }
                    }
                    (None, None) => {}
                    _ => return Err(bad()),
                }
            }
        }
        for e in &entries {
            self.bytes[e.value.clone()].fill(0);
        }
        self.bytes[at..at + 2 + entries.len() * 12 + 4].fill(0);
        Ok(())
    }

    fn edit_ifd(
        &mut self,
        at: usize,
        strip: bool,
        drop_xmp: bool,
        main: bool,
        w: u32,
        h: u32,
    ) -> Result<(), Error> {
        let (entries, next) = self.ifd(at)?;
        if !main && next != 0 {
            return Err(bad());
        }
        let mut kept = 0;
        for e in &entries {
            if strip && e.tag == 0x014a {
                return Err(bad());
            }
            let remove =
                drop_xmp && e.tag == 700 || strip && (e.tag == 0x8825 || private_tag(e.tag));
            if matches!(e.tag, 0x8769 | 0x8825) {
                let child = self.one(e)? as usize;
                if !main || child == at || child < 8 {
                    return Err(bad());
                }
                if e.tag == 0x8825 {
                    if strip {
                        self.clear_ifd(child, false)?;
                    }
                } else {
                    self.edit_ifd(child, strip, drop_xmp, false, w, h)?;
                }
            }
            if remove {
                self.bytes[e.value.clone()].fill(0);
                continue;
            }
            match e.tag {
                0x0112 => self.set(e, 1)?,
                0x0100 | 0xa002 => self.set(e, w)?,
                0x0101 | 0xa003 => self.set(e, h)?,
                _ => {}
            }
            self.bytes.copy_within(e.at..e.at + 12, at + 2 + kept * 12);
            kept += 1;
        }
        if main && next != 0 {
            if next as usize == at {
                return Err(bad());
            }
            self.clear_ifd(next as usize, true)?;
        }
        self.put16(at, kept as u16);
        self.bytes[at + 2 + kept * 12..at + 2 + entries.len() * 12 + 4].fill(0);
        Ok(())
    }

    // 写一份小 TIFF；字段的值按原字节序复制，IFD 指针由调用者重建。
    fn write_ifd(&mut self, fields: &[Field]) -> Result<usize, Error> {
        let size = fields
            .iter()
            .try_fold(7usize + fields.len() * 12, |n, f| {
                n.checked_add(f.3.len() + 1)
            })
            .ok_or_else(bad)?;
        if self.bytes.len() + size > crate::limits::MAX_METADATA_BYTES {
            return Err(bad());
        }
        if !self.bytes.len().is_multiple_of(2) {
            self.bytes.push(0);
        }
        let at = self.bytes.len();
        self.bytes.resize(at + 2 + 12 * fields.len() + 4, 0);
        self.put16(at, u16::try_from(fields.len()).map_err(|_| bad())?);
        for (i, (tag, typ, count, data)) in fields.iter().enumerate() {
            let a = at + 2 + 12 * i;
            self.put16(a, *tag);
            self.put16(a + 2, *typ);
            self.put32(a + 4, *count);
            if data.len() <= 4 {
                self.bytes[a + 8..a + 8 + data.len()].copy_from_slice(data);
            } else {
                if !self.bytes.len().is_multiple_of(2) {
                    self.bytes.push(0);
                }
                self.put32(a + 8, u32::try_from(self.bytes.len()).map_err(|_| bad())?);
                self.bytes.extend_from_slice(data);
            }
        }
        Ok(at)
    }

    fn blank(le: bool) -> Self {
        Self {
            bytes: if le {
                b"II*\0\0\0\0\0".to_vec()
            } else {
                b"MM\0*\0\0\0\0".to_vec()
            },
            le,
        }
    }
}

type Field = (u16, u16, u32, Vec<u8>);

fn reduced_tiff(src: &Tiff, strip: bool) -> Result<Vec<u8>, Error> {
    let mut out = Tiff::blank(src.le);
    let (entries, _) = src.ifd(src.u32(4)? as usize)?;
    let mut total = 8usize;
    let mut field = |e: &Entry| {
        total = total.checked_add(12 + e.value.len() + 1).ok_or_else(bad)?;
        if total > crate::limits::MAX_METADATA_BYTES {
            return Err(bad());
        }
        Ok((e.tag, e.typ, e.count, src.bytes[e.value.clone()].to_vec()))
    };
    let mut main: Vec<Field> = entries
        .iter()
        .filter(|e| {
            matches!(
                e.tag,
                0x010e
                    | 0x010f
                    | 0x0110
                    | 0x011a
                    | 0x011b
                    | 0x0128
                    | 0x0131
                    | 0x0132
                    | 0x013b
                    | 0x8298
            )
        })
        .map(&mut field)
        .collect::<Result<_, Error>>()?;
    main.push((0x0112, 3, 1, out.u16_bytes(1).to_vec()));
    for (tag, allowed) in [(0x8769, true), (0x8825, !strip)] {
        if !allowed {
            continue;
        }
        if let Some(e) = entries.iter().find(|e| e.tag == tag) {
            let (children, _) = src.ifd(src.one(e)? as usize)?;
            let fields: Vec<Field> = children
                .iter()
                .filter(|e| e.tag != 0x927c && e.tag != 0xa005 && !(strip && private_tag(e.tag)))
                .map(&mut field)
                .collect::<Result<_, Error>>()?;
            let ptr = out.write_ifd(&fields)?;
            main.push((
                tag,
                4,
                1,
                out.u32_bytes(u32::try_from(ptr).map_err(|_| bad())?)
                    .to_vec(),
            ));
        }
    }
    main.sort_by_key(|f| f.0);
    let at = out.write_ifd(&main)?;
    out.put32(4, u32::try_from(at).map_err(|_| bad())?);
    Ok(out.bytes)
}

pub fn edit(bytes: &[u8], whole: bool, strip: bool, w: u32, h: u32) -> Result<Vec<u8>, Error> {
    let mut t = Tiff::new(bytes)?;
    if whole {
        t = Tiff::new(&reduced_tiff(&t, strip)?)?;
    }
    let at = t.u32(4)? as usize;
    let drop_xmp = strip
        || t.ifd(at)?.0.iter().filter(|e| e.tag == 700).any(|e| {
            super::xmp::packet(&t.bytes[e.value.clone()])
                .is_none_or(|xml| super::xmp::aigc_values(xml).is_err())
        });
    let sensitive = t.validate(strip, drop_xmp)?;
    t.edit_ifd(at, strip, drop_xmp, true, w, h)?;
    // 只看原来放敏感值的地方清没清零；别的字段碰巧同值（0/1、72/1）不算没清掉
    if sensitive
        .into_iter()
        .any(|r| t.bytes[r].iter().any(|&b| b != 0))
    {
        return Err(bad());
    }
    let parsed = ::exif::Reader::new()
        .read_raw(t.bytes.clone())
        .map_err(|_| bad())?;
    if strip && has_location(&parsed) {
        return Err(bad());
    }
    Ok(t.bytes)
}

/// 各目录里的 IPTC、Photoshop 块（0x83BB、0x8649），没有的交空的；第一个目录读不通才报错。
pub(crate) fn photoshop(bytes: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let t = Tiff::new(bytes)?;
    let main = t.u32(4)? as usize;
    t.ifd(main)?;
    let (mut pending, mut seen, mut out) = (vec![main], Vec::new(), Vec::new());
    while let Some(at) = pending.pop() {
        if seen.contains(&at) || seen.len() >= 8 {
            continue;
        }
        seen.push(at);
        let Ok((entries, next)) = t.ifd(at) else {
            continue;
        };
        pending.push(next as usize);
        for e in &entries {
            match e.tag {
                0x83bb | 0x8649 => out.push(t.bytes[e.value.clone()].to_vec()),
                0x8769 => pending.extend(t.one(e).map(|at| at as usize)),
                _ => {}
            }
        }
    }
    Ok(out)
}

/// 去位置时连着去的：`MakerNote`、机主名、机身和镜头序列号，和可能写着地点的 IPTC、Photoshop 块。
fn private_tag(tag: u16) -> bool {
    matches!(
        tag,
        0x927c | 0xa430 | 0xa431 | 0xa435 | 0xc62f | 0x83bb | 0x8649
    )
}

pub fn has_location(e: &::exif::Exif) -> bool {
    e.fields()
        .any(|f| f.tag.context() == ::exif::Context::Gps || private_tag(f.tag.number()))
}

/// 有哪几类要去掉的，标签和 [`has_location`] 一致。
#[cfg(feature = "svg")]
pub(crate) fn private(e: &::exif::Exif) -> super::private::Private {
    let mut out = super::private::Private::default();
    for f in e.fields() {
        match f.tag {
            ::exif::Tag::BodySerialNumber
            | ::exif::Tag::LensSerialNumber
            | ::exif::Tag::CameraOwnerName => out.serial = true,
            t if t.number() == 0xc62f => out.serial = true,
            t if t.context() != ::exif::Context::Gps && private_tag(t.number()) => out.other = true,
            // 纬度、经度、目的地、区域名；只写了版本号、时间的不算带位置
            t if t.context() == ::exif::Context::Gps => {
                if matches!(t.number(), 2 | 4 | 20 | 22 | 28) {
                    out.location = true;
                } else {
                    out.other = true;
                }
            }
            _ => {}
        }
    }
    out
}

pub fn comment(e: &::exif::Exif) -> Option<String> {
    let field = e.get_field(::exif::Tag::UserComment, ::exif::In::PRIMARY)?;
    let ::exif::Value::Undefined(v, _) = &field.value else {
        return None;
    };
    let body = v.get(8..)?;
    match v.get(..8)? {
        b"ASCII\0\0\0" | b"\0\0\0\0\0\0\0\0" => String::from_utf8(body.to_vec()).ok(),
        b"UNICODE\0" => {
            let (le, b) = if let Some(rest) = body.strip_prefix(b"\xff\xfe") {
                (true, rest)
            } else if let Some(rest) = body.strip_prefix(b"\xfe\xff") {
                (false, rest)
            } else {
                (e.little_endian(), body)
            };
            let (chunks, remainder) = b.as_chunks::<2>();
            if !remainder.is_empty() {
                return None;
            }
            let units = chunks
                .iter()
                .map(|x| {
                    if le {
                        u16::from_le_bytes([x[0], x[1]])
                    } else {
                        u16::from_be_bytes([x[0], x[1]])
                    }
                })
                .collect::<Vec<_>>();
            String::from_utf16(&units).ok()
        }
        _ => None,
    }
    .map(|s| s.trim_end_matches('\0').to_string())
}

/// 插入 UserComment，原来的外部值偏移不变。已有 UserComment 时不覆盖。
pub fn with_comment(bytes: &[u8], raw: &str) -> Result<Vec<u8>, Error> {
    let mut t = Tiff::new(bytes)?;
    let (main, _) = t.ifd(t.u32(4)? as usize)?;
    let data = comment_data(raw, t.le);
    let field = (0x9286, 7, data.len() as u32, data);
    // 只复制条目本身，外部值仍在原来的位置。子 IFD 新加的字段在末尾。
    let append_table = |t: &mut Tiff, entries: &[Entry], new: Field| -> Result<usize, Error> {
        if entries.iter().any(|e| e.tag == new.0) {
            return Err(Error::MetadataUnsupported(
                "几处 AIGC 标识互相不一致，目标格式放不下全部".into(),
            ));
        }
        let count = u16::try_from(entries.len() + 1).map_err(|_| bad())?;
        if !t.bytes.len().is_multiple_of(2) {
            t.bytes.push(0);
        }
        let new_at = t.bytes.len();
        let mut table = Vec::new();
        table.extend_from_slice(&t.u16_bytes(count));
        let (tag, typ, n, data) = new;
        let data_at = new_at + 2 + usize::from(count) * 12 + 4;
        let mut record = Vec::with_capacity(12);
        record.extend_from_slice(&t.u16_bytes(tag));
        record.extend_from_slice(&t.u16_bytes(typ));
        record.extend_from_slice(&t.u32_bytes(n));
        if data.len() > 4 {
            record.extend_from_slice(&t.u32_bytes(u32::try_from(data_at).map_err(|_| bad())?));
        } else {
            record.extend_from_slice(&data);
            record.resize(12, 0);
        }
        let insert = entries
            .iter()
            .position(|e| e.tag > tag)
            .unwrap_or(entries.len());
        for entry in entries {
            table.extend_from_slice(&t.bytes[entry.at..entry.at + 12]);
        }
        table.splice(2 + insert * 12..2 + insert * 12, record);
        table.extend_from_slice(&[0; 4]);
        if data.len() > 4 {
            table.extend_from_slice(&data);
        }
        t.bytes.extend_from_slice(&table);
        Ok(new_at)
    };
    if let Some(pointer) = main.iter().find(|e| e.tag == 0x8769) {
        let (entries, _) = t.ifd(t.one(pointer)? as usize)?;
        let ptr = append_table(&mut t, &entries, field)?;
        t.set(pointer, u32::try_from(ptr).map_err(|_| bad())?)?;
    } else {
        let ptr = t.write_ifd(&[field])?;
        let value = t.u32_bytes(u32::try_from(ptr).map_err(|_| bad())?).to_vec();
        let main_ptr = append_table(&mut t, &main, (0x8769, 4, 1, value))?;
        t.put32(4, u32::try_from(main_ptr).map_err(|_| bad())?);
    }
    ::exif::Reader::new()
        .read_raw(t.bytes.clone())
        .map_err(|_| bad())?;
    Ok(t.bytes)
}

fn minimal_data(data: Vec<u8>, le: bool) -> Result<Vec<u8>, Error> {
    let mut t = Tiff::blank(le);
    let child = t.write_ifd(&[(
        0x9286,
        7,
        u32::try_from(data.len()).map_err(|_| bad())?,
        data,
    )])?;
    let ptr = t
        .u32_bytes(u32::try_from(child).map_err(|_| bad())?)
        .to_vec();
    let main = t.write_ifd(&[(0x8769, 4, 1, ptr)])?;
    t.put32(4, u32::try_from(main).map_err(|_| bad())?);
    Ok(t.bytes)
}

pub fn minimal_original(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let e = ::exif::Reader::new()
        .read_raw(bytes.to_vec())
        .map_err(|_| bad())?;
    let f = e
        .get_field(::exif::Tag::UserComment, ::exif::In::PRIMARY)
        .ok_or_else(bad)?;
    let ::exif::Value::Undefined(data, _) = &f.value else {
        return Err(bad());
    };
    minimal_data(data.clone(), e.little_endian())
}

fn comment_data(raw: &str, le: bool) -> Vec<u8> {
    if raw.is_ascii() {
        let mut data = b"ASCII\0\0\0".to_vec();
        data.extend_from_slice(raw.as_bytes());
        data
    } else {
        let mut data = b"UNICODE\0".to_vec();
        for unit in raw.encode_utf16() {
            data.extend_from_slice(&if le {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        data
    }
}

pub fn minimal(raw: &str) -> Result<Vec<u8>, Error> {
    minimal_data(comment_data(raw, false), false)
}

pub(crate) fn embedded_xmp(bytes: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let t = Tiff::new(bytes)?;
    let (entries, _) = t.ifd(t.u32(4)? as usize)?;
    entries
        .iter()
        .filter(|e| e.tag == 700)
        .map(|e| {
            if e.value.len() > crate::limits::MAX_METADATA_BYTES {
                return Err(bad());
            }
            Ok(t.bytes[e.value.clone()].to_vec())
        })
        .collect()
}
