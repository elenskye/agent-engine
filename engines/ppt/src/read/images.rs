//! 附上位图，不读取外部关系。带矢量的图附它的 PNG 后备。
use super::{Reading, Scope};
use crate::{
    Document, Result,
    model::{Element, Kind},
};
use engine_core::call::{Attachment, AttachmentContent};
use engine_image::{
    limits::{MODEL_BYTES, MODEL_EDGE},
    sniff::{self, Format},
};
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
        let bytes = if w.max(h) > MODEL_EDGE {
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
        if bytes.len() > MODEL_BYTES {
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

/// 附得出去的位图：扩展名和存着的宽高；文件头坏了读不出宽高的是 0。
fn probe(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    let ext = match sniff::image_format(b)? {
        Format::Png => "png",
        Format::Jpeg => "jpg",
        Format::Gif => "gif",
        Format::Bmp => "bmp",
        Format::Tiff => "tiff",
        Format::Webp | Format::Heic | Format::Avif | Format::Svg => return None,
    };
    let size = sniff::probe(b).ok().and_then(|p| p.raw_size);
    let (w, h) = size.unwrap_or_default();
    Some((ext, w, h))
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
        cmd.args(["-Z", &MODEL_EDGE.to_string()])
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
        if !done.status.success() || fs::metadata(&output).ok()?.len() > MODEL_BYTES as u64 {
            return None;
        }
        let resized = fs::read(&output).ok()?;
        let (format, width, height) = probe(&resized)?;
        (format == ext && width > 0 && height > 0 && width.max(height) <= MODEL_EDGE)
            .then_some(resized)
    })();
    let _ = fs::remove_dir_all(dir);
    result
}
