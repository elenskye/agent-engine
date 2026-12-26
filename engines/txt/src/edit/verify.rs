//! 核对（`docs/design.md` §8.5，根 `CLAUDE.md`「一」6）：用另一种办法看新文件对不对，不用 `write.rs` 的东西
//! （`tests/rules.rs` 守着）。
//!
//! 1. 新字节照原编码名用 core 的 `decode` 解：BOM、替换符个数和原来一样；
//! 2. 解出的文字等于在原来解出的文字上按位置 `replace_range` 算出的那份；
//! 3. 新旧字节各自按行切开：没改到的行（含行尾）逐字节一样、顺序一样，行数对得上；
//! 4. 新字节照原样再读一遍读得出、格式一样；不指定编码再认一次，认得不一样进提醒。

use std::ops::Range;

use engine_core::encoding::{Decoded, decode};

use super::Hit;
use crate::{Error, Options};

/// 从原文的行首独立核对属性和正文的边界，防止定位和写入一起改错段。
pub(crate) fn check_front(
    doc: &crate::Document,
    text: &str,
    edits: &[super::TextEdit],
    hits: &[Hit],
) -> Result<(), Error> {
    if let Some(fm) = &doc.meta.front_matter
        && doc.format == crate::Format::Markdown
    {
        let end = text
            .match_indices('\n')
            .nth((fm.last - 2) as usize)
            .map(|(i, _)| i + 1)
            .ok_or(Error::VerifyFailed)?;
        for hit in hits {
            if let Some(key) = super::given_key(&edits[hit.edit - 1]) {
                let inside = key.starts_with("fm-");
                if (inside && hit.range.end > end) || (!inside && hit.range.start < end) {
                    return Err(Error::VerifyFailed);
                }
            }
        }
    }
    Ok(())
}

/// 核对新文件；不过报 `VerifyFailed`，过了交回提醒。
pub(crate) fn check(
    old: &[u8],
    new: &[u8],
    decoded: &Decoded,
    hits: &[Hit],
    name: Option<&str>,
    opts: &Options,
) -> Result<Vec<String>, Error> {
    let fail = |_| Error::VerifyFailed;
    let enc = &decoded.encoding;
    // 1、2：照原编码解新字节，等于预期的文字
    let again = decode(new, Some(&enc.name)).map_err(fail)?;
    if again.encoding.bom != enc.bom || again.encoding.replaced != enc.replaced {
        return Err(Error::VerifyFailed);
    }
    let mut expected = decoded.text.clone();
    for h in hits.iter().rev() {
        expected.replace_range(h.range.clone(), &h.new);
    }
    if again.text != expected {
        return Err(Error::VerifyFailed);
    }
    // 3：没改到的行逐字节一样
    let width = if enc.name.starts_with("UTF-16") { 2 } else { 1 };
    let le = enc.name == "UTF-16LE";
    let before = rows(old, width, le);
    let after = rows(new, width, le);
    let starts = line_starts(&decoded.text);
    let line = |pos: usize| starts.partition_point(|&s| s <= pos) - 1;
    if before.len() != starts.len() {
        return Err(Error::VerifyFailed);
    }
    // 每处改到的行（原文），和它之后的行在新文件里挪了几行
    let spans: Vec<(usize, usize, isize)> = hits
        .iter()
        .map(|h| {
            let old_nl = decoded.text[h.range.clone()].matches('\n').count() as isize;
            let new_nl = h.new.matches('\n').count() as isize;
            (line(h.range.start), line(h.range.end), new_nl - old_nl)
        })
        .collect();
    let total: isize = spans.iter().map(|s| s.2).sum();
    if after.len() as isize != before.len() as isize + total {
        return Err(Error::VerifyFailed);
    }
    let head = before[0].start;
    if after[0].start != head || new[..head] != old[..head] {
        return Err(Error::VerifyFailed);
    }
    let mut k = 0;
    let mut shift = 0isize;
    for (l, r) in before.iter().enumerate() {
        while k < spans.len() && spans[k].1 < l {
            shift += spans[k].2;
            k += 1;
        }
        if spans[k..].iter().take_while(|s| s.0 <= l).any(|s| s.1 >= l) {
            continue; // 改到的行
        }
        let m = (l as isize + shift) as usize;
        if after
            .get(m)
            .is_none_or(|n| new[n.clone()] != old[r.clone()])
        {
            return Err(Error::VerifyFailed);
        }
    }
    // 4：再读一遍
    let reread = Options {
        encoding: Some(enc.name.clone()),
        cancel: opts.cancel.clone(),
        ..Options::default()
    };
    let format = crate::detect(name, old).map_err(|_| Error::VerifyFailed)?;
    let doc = crate::from_bytes(new, name, &reread).map_err(|e| match e {
        Error::Cancelled => Error::Cancelled,
        _ => Error::VerifyFailed,
    })?;
    if doc.format != format {
        return Err(Error::VerifyFailed);
    }
    let mut warnings = vec![];
    if opts.encoding.is_none() {
        let now = decode(new, None).ok().map(|d| d.encoding.name);
        if now.as_deref() != Some(enc.name.as_str()) {
            warnings.push(format!(
                "改完不指定编码会认成 {}；以后读这份要加 encoding: {}",
                now.as_deref().unwrap_or("认不出的编码"),
                enc.name.to_lowercase()
            ));
        }
    }
    Ok(warnings)
}

/// 按行切字节（BOM 之后）：每行连着它的行尾。`width` 是几个字节一个单位。
fn rows(bytes: &[u8], width: usize, le: bool) -> Vec<Range<usize>> {
    let bom: &[u8] = match (width, le) {
        (2, true) => &[0xFF, 0xFE],
        (2, false) => &[0xFE, 0xFF],
        _ => &[0xEF, 0xBB, 0xBF],
    };
    let mut start = if bytes.starts_with(bom) { bom.len() } else { 0 };
    let unit = |i: usize| -> Option<u16> {
        let b = bytes.get(i..i + width)?;
        Some(match (width, le) {
            (2, true) => u16::from(b[0]) | (u16::from(b[1]) << 8),
            (2, false) => (u16::from(b[0]) << 8) | u16::from(b[1]),
            _ => u16::from(b[0]),
        })
    };
    let mut out = vec![];
    let mut i = start;
    while let Some(c) = unit(i) {
        i += width;
        let end = match c {
            0x0A => Some(i),
            0x0D if unit(i) == Some(0x0A) => Some(i + width),
            0x0D => Some(i),
            _ => None,
        };
        if let Some(end) = end {
            out.push(start..end);
            start = end;
            i = end;
        }
    }
    out.push(start..bytes.len());
    out
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, b)| *b == b'\n')
            .map(|(i, _)| i + 1),
    );
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(range: Range<usize>, new: &str) -> Hit {
        Hit {
            edit: 1,
            range,
            new: new.into(),
        }
    }

    #[test]
    fn wrong_front() {
        let old = b"---\ntitle: A\n---\n\ntitle: A\n";
        let decoded = decode(old, None).unwrap();
        let opts = Options::default();
        let doc = crate::from_bytes(old, Some("a.md"), &opts).unwrap();
        let edits = [super::super::TextEdit {
            key: Some(doc.units[0].key.clone()),
            ..Default::default()
        }];
        let i = decoded.text.find('A').unwrap();
        let hits = [hit(i..i + 1, "B")];
        let wrong = b"---\ntitle: B\n---\n\ntitle: A\n";
        assert!(check(old, wrong, &decoded, &hits, Some("a.md"), &opts).is_ok());
        assert!(check_front(&doc, &decoded.text, &edits, &hits).is_err());
    }

    #[test]
    fn catches_a_wrong_new_file() {
        let old = b"one\r\ntwo\nthree\n";
        let decoded = decode(old, None).unwrap();
        let hits = [hit(4..7, "2")];
        let opts = Options::default();
        let ok = |new: &[u8]| check(old, new, &decoded, &hits, Some("a.txt"), &opts).is_ok();
        assert!(ok(b"one\r\n2\nthree\n"));
        // 改到的行的字不对、没改的行换了行尾、多了一行、BOM 多了
        assert!(!ok(b"one\r\n3\nthree\n"));
        assert!(!ok(b"one\n2\nthree\n"));
        assert!(!ok(b"one\r\n2\nthree\n\n"));
        assert!(!ok(b"\xEF\xBB\xBFone\r\n2\nthree\n"));
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn rows_keep_their_endings() {
        assert_eq!(rows(b"a\r\nb\rc\n", 1, false), [0..3, 3..5, 5..7, 7..7]);
        assert_eq!(rows(b"\xEF\xBB\xBFx", 1, false), [3..4]);
        assert_eq!(rows(&[0xFF, 0xFE, b'a', 0, 0x0A, 0], 2, true), [2..6, 6..6]);
    }
}
