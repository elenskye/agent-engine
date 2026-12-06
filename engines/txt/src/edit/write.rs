//! 写回（`docs/design.md` §8.4）：原字节按行切开，只把改到的几行重新编码，别的行和 BOM 原字节照搬。
//!
//! 改到的行先查往返：原来的字编回去要和原字节一字不差，不然拒绝（`Unwritable`）；新字写不出拒绝（`Unencodable`）。
//! 新字里的换行照原文近处的行尾写。核对不在这里（`verify.rs`，另一种办法）。

use std::collections::HashMap;
use std::ops::Range;

use engine_core::encoding::Encoding;
use engine_core::encoding::encoding_rs::{
    Encoding as Rs, GB18030, GBK, REPLACEMENT, UTF_8, UTF_16BE, UTF_16LE,
};

use super::{Hit, LineIndex, Problem, RejectKind};
use crate::{Cancel, Error};

/// 原编码怎么写。
pub(crate) struct Codec {
    kind: Kind,
    name: String,
    /// 开头 BOM 的字节数。
    bom: usize,
}

enum Kind {
    Utf8,
    Utf16 {
        le: bool,
    },
    /// GBK：encoding_rs 按 GB18030 解，写的时候先 GBK、写不出再看能不能用 GB18030 的四字节写法。
    Gbk,
    Other(&'static Rs),
}

impl Codec {
    /// 解码认出的编码 → 写法。encoding_rs 编不了的（HZ）报 `ReadOnlyEncoding`。
    pub(crate) fn new(enc: &Encoding, bytes: &[u8]) -> Result<Codec, Error> {
        let read_only = || Error::ReadOnlyEncoding(enc.name.clone());
        let rs = Rs::for_label(enc.name.as_bytes()).ok_or_else(read_only)?;
        let kind = if rs == REPLACEMENT {
            return Err(read_only());
        } else if rs == UTF_8 {
            Kind::Utf8
        } else if rs == UTF_16LE || rs == UTF_16BE {
            Kind::Utf16 { le: rs == UTF_16LE }
        } else if rs == GBK {
            Kind::Gbk
        } else {
            Kind::Other(rs)
        };
        let bom = if enc.bom {
            Rs::for_bom(bytes).map_or(0, |(_, len)| len)
        } else {
            0
        };
        Ok(Codec {
            kind,
            name: enc.name.clone(),
            bom,
        })
    }

    /// 几个字节一个单位（找换行用）。
    fn unit(&self) -> usize {
        match self.kind {
            Kind::Utf16 { .. } => 2,
            _ => 1,
        }
    }

    /// 编成原编码的字节；写不出的字交回（去重、按出现顺序）。`four`：GBK 文件能不能用 GB18030 的四字节写法。
    fn encode(&self, s: &str, four: bool) -> Result<Vec<u8>, Vec<char>> {
        match self.kind {
            Kind::Utf8 => Ok(s.as_bytes().to_vec()),
            Kind::Utf16 { le } => Ok(s
                .encode_utf16()
                .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
                .collect()),
            Kind::Gbk => {
                let (b, _, bad) = GBK.encode(s);
                if !bad {
                    return Ok(b.into_owned());
                }
                // 一个字一个字写：GBK 写得出的照 GBK（€ 是一个字节 0x80），写不出的看能不能用四字节
                let mut out = vec![];
                let mut missing = vec![];
                let mut buf = [0u8; 4];
                for c in s.chars() {
                    let one = c.encode_utf8(&mut buf);
                    let (b, _, bad) = GBK.encode(one);
                    if !bad {
                        out.extend_from_slice(&b);
                        continue;
                    }
                    let (b, _, bad) = GB18030.encode(one);
                    if four && !bad {
                        out.extend_from_slice(&b);
                    } else if !missing.contains(&c) {
                        missing.push(c);
                    }
                }
                if missing.is_empty() {
                    Ok(out)
                } else {
                    Err(missing)
                }
            }
            Kind::Other(rs) => {
                let (b, _, bad) = rs.encode(s);
                if !bad {
                    return Ok(b.into_owned());
                }
                let mut missing = vec![];
                let mut buf = [0u8; 4];
                for c in s.chars() {
                    if rs.encode(c.encode_utf8(&mut buf)).2 && !missing.contains(&c) {
                        missing.push(c);
                    }
                }
                Err(missing)
            }
        }
    }
}

/// 原字节的一行：内容和行尾（最后一行没有行尾）。
struct RawLine {
    content: Range<usize>,
    ending: Range<usize>,
}

/// 按行切原字节（BOM 之后）：UTF-16 按两个字节一个单位找 CR、LF，别的编码按字节找
/// （GBK、Big5、Shift_JIS、EUC 的后字节都在 0x40 以上，不会是 0x0A、0x0D）。
fn split_lines(bytes: &[u8], codec: &Codec) -> Vec<RawLine> {
    let unit = codec.unit();
    let le = matches!(codec.kind, Kind::Utf16 { le: true });
    let at = |i: usize| -> Option<u16> {
        let b = bytes.get(i..i + unit)?;
        Some(match unit {
            2 if le => u16::from_le_bytes([b[0], b[1]]),
            2 => u16::from_be_bytes([b[0], b[1]]),
            _ => b[0] as u16,
        })
    };
    let mut lines = vec![];
    let mut start = codec.bom;
    let mut i = start;
    while i + unit <= bytes.len() {
        match at(i) {
            Some(0x0D) => {
                let len = if at(i + unit) == Some(0x0A) {
                    2 * unit
                } else {
                    unit
                };
                lines.push(RawLine {
                    content: start..i,
                    ending: i..i + len,
                });
                i += len;
                start = i;
            }
            Some(0x0A) => {
                lines.push(RawLine {
                    content: start..i,
                    ending: i..i + unit,
                });
                i += unit;
                start = i;
            }
            _ => i += unit,
        }
    }
    lines.push(RawLine {
        content: start..bytes.len(),
        ending: bytes.len()..bytes.len(),
    });
    lines
}

/// GBK 文件里本来就有 GB18030 四字节写法的字，新字才能用四字节写。
fn four_bytes(codec: &Codec, text: &str) -> bool {
    matches!(codec.kind, Kind::Gbk) && {
        let (_, _, bad) = GBK.encode(text);
        bad && text
            .chars()
            .any(|c| c != '\u{fffd}' && !c.is_ascii() && GBK.encode(c.encode_utf8(&mut [0; 4])).2)
    }
}

/// 新字在原编码里写不出的几处。整批有别的问题时也先查一遍，一次报全。
pub(crate) fn unencodable(codec: &Codec, text: &str, hits: &[Hit]) -> Vec<Problem> {
    let four = four_bytes(codec, text);
    let mut problems = vec![];
    for h in hits {
        if let Err(missing) = codec.encode(&h.new, four) {
            let shown: String = missing.iter().take(5).map(|c| format!("「{c}」")).collect();
            problems.push(Problem {
                edit: h.edit,
                range: h.range.clone(),
                kind: RejectKind::Unencodable,
                why: format!(
                    "新字里有 {} 写不出的字{shown}；换成写得出的字，或请用户先另存成 UTF-8",
                    codec.name
                ),
            });
        }
    }
    problems
}

/// 拼出新文件。写不出、写不回原样的几处交 `Ok(Err(问题))`；`hits` 已按起点排好、互不重叠。
pub(crate) fn splice(
    bytes: &[u8],
    text: &str,
    index: &LineIndex,
    codec: &Codec,
    hits: &[Hit],
    cancel: &Cancel,
) -> Result<Result<Vec<u8>, Vec<Problem>>, Error> {
    let lines = split_lines(bytes, codec);
    if lines.len() != index.count() {
        // 解码和按字节切出来的行数对不上：这种编码照原样写不回
        return Err(Error::ReadOnlyEncoding(codec.name.clone()));
    }
    let four = four_bytes(codec, text);
    let mut problems = unencodable(codec, text, hits);
    // 几处落在同一行上的并成一组，一组一起重编
    let mut groups: Vec<(usize, usize, Vec<&Hit>)> = vec![];
    for h in hits {
        let a = index.line_of(h.range.start);
        let b = index.line_of(h.range.end);
        match groups.last_mut() {
            Some((_, gb, g)) if a <= *gb => {
                *gb = (*gb).max(b);
                g.push(h);
            }
            _ => groups.push((a, b, vec![h])),
        }
    }
    // 往返：改到的行原来的字编回去要和原字节一样
    for (k, (a, b, g)) in groups.iter().enumerate() {
        if k % 256 == 0 {
            cancel.check()?;
        }
        for l in *a..=*b {
            let ok = codec
                .encode(&text[index.start(l)..index.end(l)], four)
                .is_ok_and(|e| e == bytes[lines[l].content.clone()]);
            if !ok {
                let h = g
                    .iter()
                    .find(|h| index.line_of(h.range.start) <= l && l <= index.line_of(h.range.end))
                    .unwrap_or(&g[0]);
                problems.push(Problem {
                    edit: h.edit,
                    range: index.start(l)..index.end(l),
                    kind: RejectKind::Unwritable,
                    why: format!(
                        "第 {} 行有按 {} 写不回原样的字节（解不通的字节，或有几种写法的字），改了会动到它们；换一处改，或请用户另存成 UTF-8",
                        l + 1,
                        codec.name
                    ),
                });
                break;
            }
        }
    }
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    let main = main_ending(bytes, &lines, codec);
    let mut out = Vec::with_capacity(bytes.len() + 64);
    let mut cursor = 0;
    for (k, (a, b, g)) in groups.iter().enumerate() {
        if k % 256 == 0 {
            cancel.check()?;
        }
        out.extend_from_slice(&bytes[cursor..lines[*a].content.start]);
        let rows = new_rows(bytes, text, index, &lines, &main, *a, *b, g);
        for (n, (row, ending)) in rows.iter().enumerate() {
            match codec.encode(row, four) {
                Ok(e) => out.extend_from_slice(&e),
                Err(_) => return Err(Error::VerifyFailed),
            }
            if n + 1 < rows.len() {
                out.extend_from_slice(ending);
            }
        }
        cursor = lines[*b].content.end;
    }
    out.extend_from_slice(&bytes[cursor..]);
    Ok(Ok(out))
}

/// 一组（第 a–b 行）改完的行：每行的字和它后面的行尾字节（最后一行的行尾不在这一组里，照搬原文）。
#[allow(clippy::too_many_arguments)]
fn new_rows<'a>(
    bytes: &'a [u8],
    text: &str,
    index: &LineIndex,
    lines: &[RawLine],
    main: &'a [u8],
    a: usize,
    b: usize,
    group: &[&Hit],
) -> Vec<(String, &'a [u8])> {
    let ending = |l: usize| &bytes[lines[l].ending.clone()];
    let mut rows = vec![];
    let mut row = String::new();
    // 原文里 [from, to) 这一段照抄，遇到换行就收一行，行尾用原文那一行的
    let copy = |rows: &mut Vec<(String, &'a [u8])>, row: &mut String, from: usize, to: usize| {
        let mut p = from;
        for (i, _) in text[from..to].match_indices('\n') {
            let at = from + i;
            row.push_str(&text[p..at]);
            rows.push((std::mem::take(row), ending(index.line_of(at))));
            p = at + 1;
        }
        row.push_str(&text[p..to]);
    };
    let mut p = index.start(a);
    for h in group {
        copy(&mut rows, &mut row, p, h.range.start);
        // old 里原来的行尾，按先后对应 new 里的换行
        let first = index.line_of(h.range.start);
        let last = index.line_of(h.range.end);
        let covered: Vec<&[u8]> = (first..last).map(ending).collect();
        let own = match ending(last) {
            e if !e.is_empty() => e,
            _ => main,
        };
        for (k, piece) in h.new.split('\n').enumerate() {
            if k > 0 {
                let e = covered
                    .get(k - 1)
                    .or(covered.last())
                    .copied()
                    .unwrap_or(own);
                rows.push((std::mem::take(&mut row), e));
            }
            row.push_str(piece);
        }
        p = h.range.end;
    }
    copy(&mut rows, &mut row, p, index.end(b));
    rows.push((row, &[]));
    rows
}

/// 全文用得最多的行尾（一样多取 LF）；一个都没有就是这种编码的 LF。
fn main_ending<'a>(bytes: &'a [u8], lines: &[RawLine], codec: &Codec) -> Vec<u8> {
    let mut count: HashMap<&'a [u8], usize> = HashMap::new();
    for l in lines {
        if !l.ending.is_empty() {
            *count.entry(&bytes[l.ending.clone()]).or_default() += 1;
        }
    }
    let lf = codec.encode("\n", false).unwrap_or_else(|_| b"\n".to_vec());
    let lf_count = count.get(lf.as_slice()).copied().unwrap_or(0);
    count
        .into_iter()
        .filter(|(_, n)| *n > lf_count)
        .max_by_key(|(e, n)| (*n, std::cmp::Reverse(e.len())))
        .map_or(lf, |(e, _)| e.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::encoding::DetectedBy;

    fn codec(name: &str, bom: bool) -> Codec {
        let enc = Encoding {
            name: name.into(),
            by: DetectedBy::Given,
            bom,
            replaced: 0,
        };
        Codec::new(&enc, b"").unwrap()
    }

    #[test]
    fn hz_is_read_only() {
        let enc = Encoding {
            name: "HZ-GB-2312".into(),
            by: DetectedBy::Pattern,
            bom: false,
            replaced: 0,
        };
        assert!(matches!(
            Codec::new(&enc, b""),
            Err(Error::ReadOnlyEncoding(_))
        ));
    }

    #[test]
    fn lines_split_on_every_ending() {
        let c = codec("UTF-8", false);
        let l = split_lines(b"a\r\nb\nc\rd", &c);
        let parts: Vec<(Range<usize>, Range<usize>)> = l
            .iter()
            .map(|l| (l.content.clone(), l.ending.clone()))
            .collect();
        assert_eq!(
            parts,
            [(0..1, 1..3), (3..4, 4..5), (5..6, 6..7), (7..8, 8..8)]
        );
        // UTF-16BE：「\n」是 00 0A
        let c = codec("UTF-16BE", false);
        let l = split_lines(&[0, b'a', 0, 0x0A, 0x4E, 0x0A], &c);
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].content, 4..6);
    }

    #[test]
    fn gbk_uses_four_bytes_only_when_the_file_has_them() {
        let c = codec("GBK", false);
        assert_eq!(c.encode("€", false).unwrap(), [0x80]);
        assert_eq!(c.encode("a😀b", false).unwrap_err(), ['😀']);
        assert_eq!(
            c.encode("😀", true).unwrap(),
            GB18030.encode("😀").0.as_ref()
        );
        let c = codec("Big5", false);
        assert_eq!(c.encode("中😀😀", false).unwrap_err(), ['😀']);
    }

    #[test]
    fn main_ending_prefers_the_most_common() {
        let c = codec("UTF-8", false);
        let bytes = b"a\r\nb\r\nc\nd";
        assert_eq!(main_ending(bytes, &split_lines(bytes, &c), &c), b"\r\n");
        let bytes = b"a\r\nb\nc";
        assert_eq!(main_ending(bytes, &split_lines(bytes, &c), &c), b"\n");
        let bytes = b"abc";
        assert_eq!(main_ending(bytes, &split_lines(bytes, &c), &c), b"\n");
        let c = codec("UTF-16LE", false);
        assert_eq!(main_ending(b"a\0", &split_lines(b"a\0", &c), &c), [0x0A, 0]);
    }
}
