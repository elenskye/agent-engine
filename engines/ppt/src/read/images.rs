//! 附上位图，不读取外部关系。
use super::{Reading, Scope};
use crate::{
    Document, Result,
    model::{Element, Kind},
};
use engine_core::call::{Attachment, AttachmentContent};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Images {
    seen: BTreeMap<String, String>,
    counts: BTreeMap<usize, usize>,
}

impl Images {
    pub(super) fn add(
        &mut self,
        doc: &Document,
        page: usize,
        element: &Element,
        scope: &Scope,
        reading: &mut Reading,
    ) -> Result<()> {
        let Kind::Picture(pic) = &element.kind else {
            return Ok(());
        };
        scope.check()?;
        let location = format!("第{page}页 [{}]", element.id);
        let Some(part) = &pic.part else {
            reading.context.push(format!("{location} 没有可附的位图。"));
            return Ok(());
        };
        if let Some(filename) = self.seen.get(part) {
            reading
                .context
                .push(format!("{location} 同一张图片：{filename}"));
            return Ok(());
        }
        let count = self.counts.entry(page).or_default();
        if *count >= 10 || reading.attachments.len() >= 20 {
            reading
                .context
                .push(format!("{location} 超过附件张数上限。"));
            return Ok(());
        }
        let Ok(bytes) = doc.media(part) else {
            reading.context.push(format!("{location} 图片读不了。"));
            return Ok(());
        };
        let Some((ext, w, h)) = probe(&bytes) else {
            reading.context.push(format!(
                "{location} 没有可附的位图（SVG 无替身、EMF、WMF 或其他格式）。"
            ));
            return Ok(());
        };
        if w == 0 || h == 0 {
            reading.context.push(format!("{location} 图片尺寸无效。"));
            return Ok(());
        }
        let bytes = if w.max(h) > 1568 {
            if u64::from(w) * u64::from(h) > 100_000_000 {
                reading
                    .context
                    .push(format!("{location} 图片像素过多，无法缩图，未附。"));
                return Ok(());
            }
            #[cfg(target_os = "macos")]
            let small = resize(&bytes, ext, scope);
            #[cfg(not(target_os = "macos"))]
            let small = None;
            scope.check()?;
            let Some(small) = small else {
                let reason = if cfg!(target_os = "macos") {
                    "缩图失败"
                } else {
                    "此平台无法缩图"
                };
                reading
                    .context
                    .push(format!("{location} {reason}，未附图片。"));
                return Ok(());
            };
            small
        } else {
            bytes
        };
        if bytes.len() > 5 * 1024 * 1024 {
            reading.context.push(format!("{location} 图片超过 5 MB。"));
            return Ok(());
        }
        let filename = format!(
            "第{page}页-{}.{ext}",
            element.id.to_string().replace('/', "-")
        );
        reading.context.push(format!("{location} 附件：{filename}"));
        reading.attachments.push(Attachment {
            filename: filename.clone(),
            mime_type: format!("image/{}", if ext == "jpg" { "jpeg" } else { ext }),
            content: AttachmentContent::Bytes(bytes),
        });
        *count += 1;
        self.seen.insert(part.clone(), filename);
        Ok(())
    }
}

fn probe(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    let be16 = |i: usize| {
        Some(u32::from(u16::from_be_bytes(
            b.get(i..i.checked_add(2)?)?.try_into().ok()?,
        )))
    };
    let le16 = |i: usize| {
        Some(u32::from(u16::from_le_bytes(
            b.get(i..i.checked_add(2)?)?.try_into().ok()?,
        )))
    };
    let be32 = |i: usize| {
        Some(u32::from_be_bytes(
            b.get(i..i.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let le32 = |i: usize| {
        Some(u32::from_le_bytes(
            b.get(i..i.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.get(12..16) == Some(b"IHDR") {
        return Some(("png", be32(16)?, be32(20)?));
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some(("gif", le16(6)?, le16(8)?));
    }
    if b.starts_with(b"BM") {
        return if le32(14)? == 12 {
            Some(("bmp", le16(18)?, le16(20)?))
        } else {
            Some((
                "bmp",
                (le32(18)? as i32).unsigned_abs(),
                (le32(22)? as i32).unsigned_abs(),
            ))
        };
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        loop {
            if *b.get(i)? != 0xff {
                return None;
            }
            while *b.get(i)? == 0xff {
                i += 1;
            }
            let marker = *b.get(i)?;
            i += 1;
            if marker == 1 || (0xd0..=0xd7).contains(&marker) {
                continue;
            }
            if matches!(marker, 0xd9 | 0xda) {
                return None;
            }
            let len = be16(i)? as usize;
            if len < 2 {
                return None;
            }
            if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                return Some(("jpg", be16(i + 5)?, be16(i + 3)?));
            }
            i = i.checked_add(len)?;
        }
    }
    let big = match b.get(..4)? {
        b"MM\0*" => true,
        b"II*\0" => false,
        _ => return None,
    };
    let u16_at = |i| if big { be16(i) } else { le16(i) };
    let u32_at = |i| if big { be32(i) } else { le32(i) };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    let (mut w, mut h) = (0, 0);
    for k in 0..count {
        let e = ifd.checked_add(2 + k * 12)?;
        let tag = u16_at(e)?;
        if matches!(tag, 256 | 257) {
            let value = match u16_at(e + 2)? {
                3 => u16_at(e + 8)?,
                4 => u32_at(e + 8)?,
                _ => continue,
            };
            if tag == 256 {
                w = value;
            } else {
                h = value;
            }
        }
        if w > 0 && h > 0 {
            return Some(("tiff", w, h));
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn resize(bytes: &[u8], ext: &str, scope: &Scope) -> Option<Vec<u8>> {
    use std::{
        fs,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
        time::Duration,
    };
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "engine-ppt-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    let result = (|| {
        let input = dir.join(format!("in.{ext}"));
        let output = dir.join(format!("out.{ext}"));
        fs::write(&input, bytes).ok()?;
        let mut cmd = Command::new("/usr/bin/sips");
        cmd.args(["-Z", "1568"])
            .arg(&input)
            .arg("--out")
            .arg(&output);
        let done = engine_core::process::run(
            &mut cmd,
            &engine_core::process::Run {
                cancel: scope.cancel.as_ref(),
                limit: Some(Duration::from_secs(15)),
                ..Default::default()
            },
        )
        .ok()?;
        if !done.status.success() || fs::metadata(&output).ok()?.len() > 5 * 1024 * 1024 {
            return None;
        }
        let resized = fs::read(&output).ok()?;
        let (format, width, height) = probe(&resized)?;
        (format == ext && width > 0 && height > 0 && width.max(height) <= 1568).then_some(resized)
    })();
    let _ = fs::remove_dir_all(dir);
    result
}
