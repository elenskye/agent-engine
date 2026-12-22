use super::*;
use crate::{
    limits::{MAX_DURATION_MS, MAX_FILE_BYTES},
    sys::{asset, audio_file},
    time::{FRAMES_PER_MS, Origin},
};
use std::{fs, io::Read};

pub(crate) const MAX_FRAMES: Frame = MAX_DURATION_MS * FRAMES_PER_MS;

fn check_file(path: &Path, cancel: &Cancel) -> Result<bool, Error> {
    cancel.check()?;
    let size = fs::metadata(path)?.len();
    if size > MAX_FILE_BYTES {
        return Err(Error::TooLarge("文件超过 4 GB".into()));
    }
    if size == 0 {
        return Err(Error::NotAudio("空文件".into()));
    }
    let mut file = fs::File::open(path)?;
    let mut head = [0; 12];
    let n = file.read(&mut head)?;
    // ISO BMFF / QuickTime（含剪辑表）必须按媒体时间线读。
    Ok(matches!(
        head.get(4..8),
        Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free")
    ) && n >= 8
        || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "m4a" | "m4b" | "m4p" | "mp4" | "mov" | "m4v" | "3gp"
            )
        }))
}

pub(crate) fn check_duration(ms: u64) -> Result<(), Error> {
    if ms > MAX_DURATION_MS {
        Err(Error::TooLarge("时长超过 12 小时".into()))
    } else {
        Ok(())
    }
}

pub fn info(path: &Path, cancel: &Cancel) -> Result<Media, Error> {
    let mut media = if check_file(path, cancel)? {
        asset::info(path, cancel)?
    } else {
        match audio_file::info(path) {
            Ok(media) => media,
            Err(Error::NotAudio(_)) => asset::info(path, cancel)?,
            Err(e) => return Err(e),
        }
    };
    if media.codec == "mp3" {
        // MP3 的章节由 AVFoundation 暴露，容器时长仍用 AudioToolbox 的结果。
        match asset::info(path, cancel) {
            Ok(additional) => {
                media.chapters = additional.chapters;
                media.metadata.extend(additional.metadata);
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => {}
        }
    }
    check_duration(media.duration_ms)?;
    cancel.check()?;
    Ok(media)
}

pub fn open(path: &Path, track: u32, cancel: &Cancel) -> Result<Box<dyn Pcm>, Error> {
    if track == 0 {
        return Err(Error::BadArgs("音轨编号从 1 起".into()));
    }
    let source: Box<dyn Source> = if check_file(path, cancel)? {
        Box::new(asset::Reader::open(path, track, cancel)?)
    } else {
        match audio_file::Reader::open(path, track) {
            Ok(reader) => Box::new(reader),
            Err(Error::NotAudio(_)) => Box::new(asset::Reader::open(path, track, cancel)?),
            Err(e) => return Err(e),
        }
    };
    cancel.check()?;
    Ok(Box::new(Timeline {
        origin: source.origin(),
        source,
        cancel: cancel.clone(),
        position: 0,
        gap: 0,
        pending: Vec::new(),
        offset: 0,
        ended: false,
    }))
}

/// 系统逐块交回 16 kHz PCM，带相对音轨开头的绝对帧号。
pub(crate) trait Source {
    fn origin(&self) -> Origin;
    fn next(&mut self) -> Result<Option<(i64, Vec<i16>)>, Error>;
    fn end(&self) -> Option<Frame> {
        None
    }
}

struct Timeline {
    source: Box<dyn Source>,
    cancel: Cancel,
    origin: Origin,
    position: Frame,
    gap: Frame,
    pending: Vec<i16>,
    offset: usize,
    ended: bool,
}

impl Pcm for Timeline {
    fn origin(&self) -> Origin {
        self.origin
    }

    fn read(&mut self, out: &mut [i16]) -> Result<usize, Error> {
        self.cancel.check()?;
        let out = if let Some(end) = self.source.end() {
            let len = out.len().min(end.saturating_sub(self.position) as usize);
            &mut out[..len]
        } else {
            out
        };
        if out.is_empty() {
            return Ok(0);
        }
        while self.gap == 0 && self.offset == self.pending.len() && !self.ended {
            self.cancel.check()?;
            match self.source.next()? {
                Some((start, samples)) => {
                    // 逐块按绝对位置比对。正负一帧以内视为取整误差。
                    if start.unsigned_abs() > MAX_FRAMES {
                        return Err(Error::TooLarge("时间戳超过 12 小时范围".into()));
                    }
                    let delta = start - self.position as i64;
                    self.gap = if delta > 1 { delta as Frame } else { 0 };
                    self.offset = if delta < -1 {
                        (-delta as usize).min(samples.len())
                    } else {
                        0
                    };
                    self.pending = samples;
                }
                None => {
                    self.ended = true;
                    self.gap = self
                        .source
                        .end()
                        .unwrap_or(self.position)
                        .saturating_sub(self.position);
                }
            }
        }
        let n = if self.gap > 0 {
            let n = self.gap.min(out.len() as Frame).min(16384) as usize;
            out[..n].fill(0);
            self.gap -= n as Frame;
            n
        } else {
            let n = out.len().min(self.pending.len() - self.offset);
            out[..n].copy_from_slice(&self.pending[self.offset..self.offset + n]);
            self.offset += n;
            n
        };
        self.position += n as Frame;
        if self.position > MAX_FRAMES {
            return Err(Error::TooLarge("时长超过 12 小时".into()));
        }
        Ok(n)
    }
}

/// 从 PCM 当前所在的起点起顺读，范围须完整可读。
pub fn export(
    pcm: &mut dyn Pcm,
    range: Range<Frame>,
    format: Format,
    out: &Path,
    cancel: &Cancel,
) -> Result<Exported, Error> {
    cancel.check()?;
    if range.start >= range.end || range.end > MAX_FRAMES {
        return Err(Error::BadArgs("裁切范围不合法".into()));
    }
    if pcm.skip(range.start, cancel)? != range.start {
        return Err(Error::BadArgs("裁切范围超出音轨".into()));
    }
    let mut writer = audio_file::Writer::create(out, format)?;
    let frames = range.end - range.start;
    let result = (|| {
        let mut remaining = frames;
        let mut buf = [0; 16384];
        while remaining > 0 {
            cancel.check()?;
            let want = remaining.min(buf.len() as Frame) as usize;
            let n = pcm.read(&mut buf[..want])?;
            if n == 0 {
                return Err(Error::BadArgs("裁切范围超出音轨".into()));
            }
            writer.write(&buf[..n])?;
            remaining -= n as Frame;
        }
        cancel.check()?;
        writer.finish()?;
        let delay = if format == Format::M4a {
            asset::export_delay(out, audio_file::priming(out)?, frames)?
        } else {
            0
        };
        Ok(Exported { frames, delay })
    })();
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Timestamped {
        blocks: std::vec::IntoIter<(i64, Vec<i16>)>,
    }

    impl Source for Timestamped {
        fn origin(&self) -> Origin {
            Origin {
                num: 1001,
                den: 30000,
            }
        }
        fn end(&self) -> Option<Frame> {
            Some(22)
        }
        fn next(&mut self) -> Result<Option<(i64, Vec<i16>)>, Error> {
            Ok(self.blocks.next())
        }
    }

    #[test]
    fn gaps_overlaps_and_rounding_use_absolute_timestamps() {
        for chunk in [1, 7, 16384] {
            let source = Timestamped {
                blocks: vec![
                    (0, vec![1; 4]),
                    (5, vec![2; 4]),  // 一帧取整误差
                    (12, vec![3; 4]), // 四帧空档
                    (14, vec![4; 4]), // 两帧重叠
                    (18, vec![5; 2]),
                ]
                .into_iter(),
            };
            let mut timeline = Timeline {
                origin: source.origin(),
                source: Box::new(source),
                cancel: Cancel::new(),
                position: 0,
                gap: 0,
                pending: Vec::new(),
                offset: 0,
                ended: false,
            };
            let mut buf = vec![0; chunk];
            let mut result = Vec::new();
            loop {
                let n = timeline.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                result.extend_from_slice(&buf[..n]);
            }
            assert_eq!(
                timeline.origin(),
                Origin {
                    num: 1001,
                    den: 30000
                }
            );
            assert_eq!(
                result,
                [
                    1, 1, 1, 1, 2, 2, 2, 2, 0, 0, 0, 0, 3, 3, 3, 3, 4, 4, 5, 5, 0, 0
                ]
            );
        }
    }
}
