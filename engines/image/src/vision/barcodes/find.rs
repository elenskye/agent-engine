//! 切块找，合并重复的，拆二维码的内容。

use std::collections::BTreeSet;

use super::{Barcode, Content};
use crate::Error;
use crate::vision::{Bounds, Gray, Quad, around, tiles};
use engine_core::Cancel;

/// 整张看漏掉的小码：先用大块、再用小块找一遍，块之间重叠一半。码的一格不到两个像素就认不出，
/// 小块里还找不到的多半也看不清了。
const WINDOWS: [usize; 2] = [1600, 800];
/// 离块边不到这么多像素的可能被切掉了一截，由隔壁那块认。
const EDGE: f64 = 3.0;

/// 系统交回的一个码，坐标归一化到交进去的那一块。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    pub kind: &'static str,
    pub text: Option<String>,
    /// 原始码字。
    pub raw: Option<Vec<u8>>,
    /// 二维码的版本（1–40）。
    pub version: Option<u32>,
    pub quad: Quad,
    pub confidence: f32,
}

pub(super) fn find(
    gray: &Gray<'_>,
    cancel: &Cancel,
    mut look: impl FnMut(&Gray<'_>) -> Result<Vec<Found>, Error>,
) -> Result<Vec<Barcode>, Error> {
    tiles::check(gray)?;
    let (w, h) = (gray.width as usize, gray.height as usize);
    let mut windows = vec![(0, 0, w, h)];
    let mut seen: BTreeSet<_> = windows.iter().copied().collect();
    for limit in WINDOWS {
        windows.extend(
            tiles::halves(w, h, limit)
                .into_iter()
                .filter(|window| seen.insert(*window)),
        );
    }
    let mut out: Vec<(Area, Barcode)> = Vec::new();
    for (x, y, width, height) in windows {
        cancel.check()?;
        let tile = Gray {
            width: width as u32,
            height: height as u32,
            stride: gray.stride,
            pixels: &gray.pixels[y * gray.stride + x..],
        };
        for found in look(&tile)? {
            let place = |v: f64, start: usize, size: usize, whole: usize| {
                (start as f64 + v * size as f64) / whole as f64
            };
            let quad = found
                .quad
                .map(|(u, v)| (place(u, x, width, w), 1.0 - place(1.0 - v, y, height, h)));
            if quad.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
                continue;
            }
            let bounds = around(quad);
            let area = Area::new(bounds, w, h);
            let cut = x > 0 && area.left < x as f64 + EDGE
                || y > 0 && area.top < y as f64 + EDGE
                || x + width < w && area.right > (x + width) as f64 - EDGE
                || y + height < h && area.bottom > (y + height) as f64 - EDGE;
            if cut {
                continue;
            }
            let code = Barcode {
                kind: found.kind,
                content: content(&found),
                bounds,
                confidence: found.confidence,
            };
            match out.iter().position(|(old, _)| old.same(area)) {
                Some(at) if better(&(area, &code), &(out[at].0, &out[at].1)) => {
                    out[at] = (area, code);
                }
                Some(_) => {}
                None => out.push((area, code)),
            }
        }
    }
    out.sort_by(|(a, _), (b, _)| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
    Ok(out.into_iter().map(|(_, code)| code).collect())
}

/// 像素框，左上角为原点。
#[derive(Clone, Copy, Debug)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    fn new(b: Bounds, w: usize, h: usize) -> Self {
        let (w, h) = (w as f64, h as f64);
        Self {
            left: b.x * w,
            top: (1.0 - b.y - b.height) * h,
            right: (b.x + b.width) * w,
            bottom: (1.0 - b.y) * h,
        }
    }

    fn size(self) -> f64 {
        (self.right - self.left) * (self.bottom - self.top)
    }

    /// 小的那个的中心在大的里面，就是同一个码（一维码每次认到的高矮不一样）。
    fn same(self, other: Self) -> bool {
        let (small, large) = if self.size() < other.size() {
            (self, other)
        } else {
            (other, self)
        };
        let x = (small.left + small.right) / 2.0;
        let y = (small.top + small.bottom) / 2.0;
        (large.left..=large.right).contains(&x) && (large.top..=large.bottom).contains(&y)
    }
}

/// 同一个码认了几次：读得出内容的、有把握的、框大的优先。
fn better(new: &(Area, &Barcode), old: &(Area, &Barcode)) -> bool {
    let rank = |(area, code): &(Area, &Barcode)| {
        let read = !matches!(code.content, Content::Unreadable);
        (read, code.confidence, area.size())
    };
    let (a, b) = (rank(new), rank(old));
    a.0.cmp(&b.0)
        .then(a.1.total_cmp(&b.1))
        .then(a.2.total_cmp(&b.2))
        .is_gt()
}

fn content(found: &Found) -> Content {
    if let Some(text) = found.text.as_ref().filter(|t| !t.is_empty()) {
        return Content::Text(text.clone());
    }
    match (&found.raw, found.version) {
        (Some(raw), Some(version)) if !raw.is_empty() => {
            qr_bytes(raw, version).map_or_else(|| Content::Codewords(raw.clone()), Content::Bytes)
        }
        (Some(raw), None) if !raw.is_empty() => Content::Codewords(raw.clone()),
        _ => Content::Unreadable,
    }
}

/// 从二维码的数据码字里取出字节：只认一整段字节模式的，别的写法不猜。
fn qr_bytes(raw: &[u8], version: u32) -> Option<Vec<u8>> {
    // 四位模式（4 = 字节）、长度（10 版起 16 位，以前 8 位）、内容，都不按字节对齐。
    let nibble = |i: usize| {
        let byte = raw.get(i / 2)?;
        Some(usize::from(if i.is_multiple_of(2) {
            byte >> 4
        } else {
            byte & 15
        }))
    };
    if nibble(0)? != 4 {
        return None;
    }
    let digits = if version >= 10 { 4 } else { 2 };
    let length = (1..=digits).try_fold(0, |sum, i| Some(sum * 16 + nibble(i)?))?;
    let start = 1 + digits;
    let bytes = (0..length)
        .map(|i| Some((nibble(start + i * 2)? * 16 + nibble(start + i * 2 + 1)?) as u8))
        .collect::<Option<Vec<_>>>()?;
    // 后面还有别的段就不是全部内容；正好装满时没有结束符。
    let ended = nibble(start + length * 2).is_none_or(|mode| mode == 0);
    (length > 0 && ended).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: Option<&str>, quad: Quad) -> Found {
        Found {
            kind: "QR",
            text: text.map(str::to_owned),
            raw: None,
            version: None,
            quad,
            confidence: 1.0,
        }
    }

    /// 假的识别：码画成一块纯黑，块里黑的部分有多大就交回多大。
    fn fake(tile: &Gray<'_>, least: f64) -> Vec<Found> {
        let (w, h) = (tile.width as usize, tile.height as usize);
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for y in 0..h {
            for (x, p) in tile.pixels[y * tile.stride..][..w].iter().enumerate() {
                if *p == 0 {
                    (left, top) = (left.min(x), top.min(y));
                    (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
                }
            }
        }
        let share = right.saturating_sub(left) as f64 / w.max(h) as f64;
        if left >= right || share < least {
            return Vec::new();
        }
        let (l, r) = (left as f64 / w as f64, right as f64 / w as f64);
        let (t, b) = (1.0 - top as f64 / h as f64, 1.0 - bottom as f64 / h as f64);
        vec![found(Some("a"), [(l, t), (r, t), (r, b), (l, b)])]
    }

    #[test]
    fn small_codes_in_long_images_are_found_once_and_whole() {
        let (w, h) = (900, 5000);
        for top in [0, 760, 1590, 2380, 4940] {
            let mut pixels = vec![255; w * h];
            for y in top..top + 60 {
                pixels[y * w + 700..y * w + 760].fill(0);
            }
            let gray = Gray {
                width: w as u32,
                height: h as u32,
                stride: w,
                pixels: &pixels,
            };
            // 整张看太小，切块才认得。
            let codes = find(&gray, &Cancel::new(), |t| Ok(fake(t, 0.03))).unwrap();
            assert_eq!(codes.len(), 1, "{top}");
            let b = codes[0].bounds;
            let pixels = (b.x * 900.0, (1.0 - b.y - b.height) * 5000.0);
            assert!((pixels.0 - 700.0).abs() < 0.01 && (pixels.1 - top as f64).abs() < 0.01);
            assert!(
                (b.width * 900.0 - 60.0).abs() < 0.01 && (b.height * 5000.0 - 60.0).abs() < 0.01
            );
        }
    }

    #[test]
    fn small_images_are_looked_at_once() {
        let pixels = vec![255; 700 * 500];
        let gray = Gray {
            width: 700,
            height: 500,
            stride: 700,
            pixels: &pixels,
        };
        let mut calls = 0;
        find(&gray, &Cancel::new(), |_| {
            calls += 1;
            Ok(Vec::new())
        })
        .unwrap();
        assert_eq!(calls, 1);
        let cancel = Cancel::new();
        cancel.cancel();
        assert_eq!(
            find(&gray, &cancel, |_| unreachable!()),
            Err(Error::Cancelled)
        );
    }

    #[test]
    fn repeats_merge_but_neighbours_with_the_same_content_stay() {
        let square = |x: f64, y: f64, s: f64| [(x, y + s), (x + s, y + s), (x + s, y), (x, y)];
        let mut low = found(None, square(0.1, 0.7, 0.21));
        low.confidence = 0.4;
        let all = vec![
            low,
            found(Some("same"), square(0.11, 0.71, 0.19)),
            found(Some("same"), square(0.6, 0.7, 0.2)),
        ];
        let pixels = vec![255; 100 * 100];
        let gray = Gray {
            width: 100,
            height: 100,
            stride: 100,
            pixels: &pixels,
        };
        let codes = find(&gray, &Cancel::new(), |_| Ok(all.clone())).unwrap();
        assert_eq!(codes.len(), 2);
        assert!(
            codes
                .iter()
                .all(|c| c.content == Content::Text("same".into()))
        );
    }

    #[test]
    fn binary_payloads_come_out_of_the_codewords() {
        let head = [0x01, 0x02, 0x00, 0xff];
        // 模式 4、长度 4、内容、结束符、填充。
        let raw = [0x40, 0x40, 0x10, 0x20, 0x0f, 0xf0, 0xec, 0x11];
        assert_eq!(qr_bytes(&raw, 1).as_deref(), Some(&head[..]));
        let long = [0x40, 0x00, 0x40, 0x10, 0x20, 0x0f, 0xf0, 0xec];
        assert_eq!(qr_bytes(&long, 10).as_deref(), Some(&head[..]));
        // 正好装满、没有结束符。
        assert_eq!(qr_bytes(&raw[..6], 1).as_deref(), Some(&head[..]));
        // 数字模式、长度超出、后面还有一段：不猜。
        assert_eq!(qr_bytes(&[0x10, 0x40, 0x10], 1), None);
        assert_eq!(qr_bytes(&raw[..4], 1), None);
        let mut two = raw;
        two[5] = 0xf4;
        assert_eq!(qr_bytes(&two, 1), None);
        let mut code = found(None, [(0.0, 0.0); 4]);
        assert_eq!(content(&code), Content::Unreadable);
        code.raw = Some(raw.into());
        assert_eq!(content(&code), Content::Codewords(raw.into()));
        code.version = Some(1);
        assert_eq!(content(&code), Content::Bytes(head.into()));
        code.text = Some("a".into());
        assert_eq!(content(&code), Content::Text("a".into()));
    }
}
