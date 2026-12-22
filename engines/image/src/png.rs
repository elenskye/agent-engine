//! PNG 容器的几样小活：取 APNG 的首帧、去掉色彩块、拼一张 1×1（问系统认不认某种 `cICP`）。只搬块，不解压像素。

use crate::Error;
use crate::meta::write::png_chunk;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// 从签名后面起逐块走：类型、内容、整块；长度越界就停。
fn chunks(bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8], &[u8])> {
    let mut rest = bytes.get(8..).unwrap_or(&[]);
    std::iter::from_fn(move || {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let whole = rest.get(..len.checked_add(12)?)?;
        rest = &rest[whole.len()..];
        Some((&whole[4..8], &whole[8..8 + len], whole))
    })
}

/// 首帧单独成一张静态 PNG，和它在画布上的位置。
pub(crate) struct Still {
    pub bytes: Vec<u8>,
    pub x: u32,
    pub y: u32,
    pub size: (u32, u32),
}

/// 有独立封面的 APNG 的第一个动画帧。普通 PNG 解码器（和系统）只认 IDAT，拿到的是封面。
pub(crate) fn first_frame(bytes: &[u8], canvas: (u32, u32)) -> Result<Still, Error> {
    let bad = || Error::DecodeFailed("动画帧坏了".into());
    let mut head = None;
    let mut before = Vec::new();
    let mut region: Option<[u32; 4]> = None;
    let mut data: Vec<&[u8]> = Vec::new();
    for (kind, body, whole) in chunks(bytes) {
        match kind {
            b"IHDR" => head = Some(body),
            b"fcTL" => {
                if region.is_some() {
                    break;
                }
                let n = |i: usize| {
                    Some(u32::from_be_bytes(
                        body.get(4 + i * 4..8 + i * 4)?.try_into().ok()?,
                    ))
                };
                region = Some([n(0), n(1), n(2), n(3)].map(|v| v.unwrap_or(u32::MAX)));
            }
            b"fdAT" if region.is_some() => data.push(body.get(4..).ok_or_else(bad)?),
            b"IEND" => break,
            // 解像素要的，和说颜色的
            b"PLTE" | b"tRNS" | b"cICP" | b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"sBIT" => {
                before.extend_from_slice(whole);
            }
            _ => {}
        }
    }
    let head = head.filter(|h| h.len() == 13).ok_or_else(bad)?;
    let [w, h, x, y] = region.ok_or_else(bad)?;
    let fits = |at: u32, len: u32, total: u32| {
        len > 0 && at.checked_add(len).is_some_and(|end| end <= total)
    };
    if data.is_empty() || !fits(x, w, canvas.0) || !fits(y, h, canvas.1) {
        return Err(bad());
    }
    let mut out = SIGNATURE.to_vec();
    let mut header = [w.to_be_bytes(), h.to_be_bytes()].concat();
    header.extend_from_slice(&head[8..]);
    png_chunk(&mut out, b"IHDR", &header);
    out.extend(before);
    for part in data {
        png_chunk(&mut out, b"IDAT", part);
    }
    png_chunk(&mut out, b"IEND", &[]);
    Ok(Still {
        bytes: out,
        x,
        y,
        size: (w, h),
    })
}

/// 去掉色彩块：系统转不对的色彩，要它把像素原样交出来。
#[cfg(target_os = "macos")]
pub(crate) fn without_colour(bytes: &[u8]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    for (kind, _, whole) in chunks(bytes) {
        if !matches!(kind, b"cICP" | b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM") {
            out.extend_from_slice(whole);
        }
    }
    out
}

/// 只写了 `cICP` 的 1×1。
#[cfg(target_os = "macos")]
pub(crate) fn tiny(cicp: [u8; 4]) -> Result<Vec<u8>, Error> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&[0; 4])?;
    let mut out = SIGNATURE.to_vec();
    png_chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    png_chunk(&mut out, b"cICP", &cicp);
    png_chunk(&mut out, b"IDAT", &z.finish()?);
    png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}
