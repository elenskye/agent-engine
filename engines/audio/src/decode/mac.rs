use super::*;
use crate::{
    limits::{MAX_DURATION_MS, MAX_FILE_BYTES},
    sys::{asset, audio_file},
    time::{FRAMES_PER_MS, Origin, RATE},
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
    Ok(Box::new(Track16k::new(source, cancel.clone())?))
}

/// 系统逐块交回的单声道采样，按源采样率（[`Source::rate`]），带相对音轨开头的绝对帧号。
///
/// 不让 AVFoundation 直接出 16 kHz：它一块一块分开重采样，每块的帧数向上取整，AAC 48 kHz 一小时会晚
/// 0.3 秒，块之间还有接缝。拼好时间线以后自己连续重采样一遍。
pub(crate) trait Source {
    fn origin(&self) -> Origin;
    fn rate(&self) -> u32 {
        RATE
    }
    fn next(&mut self) -> Result<Option<Block>, Error>;
    /// 音轨按时间线该有多长，源采样率的帧数；不知道就读到完。
    fn end(&self) -> Option<Frame> {
        None
    }
    /// 同上，16 kHz 的帧数。
    fn length(&self) -> Option<Frame> {
        self.end()
    }
}

/// 开头的帧号和采样。
pub(crate) type Block = (i64, Vec<f32>);

/// 把各块按绝对位置铺成一条连续的线：空档补静音，重叠的丢掉。
struct Timeline {
    source: Box<dyn Source>,
    position: Frame,
    gap: Frame,
    pending: Vec<f32>,
    offset: usize,
    ended: bool,
}

impl Timeline {
    fn read(&mut self, out: &mut [f32], cancel: &Cancel) -> Result<usize, Error> {
        let limit = MAX_FRAMES / Frame::from(RATE) * Frame::from(self.source.rate());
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
            cancel.check()?;
            match self.source.next()? {
                Some((start, samples)) => {
                    // 逐块按绝对位置比对。正负一帧以内视为取整误差。
                    if start.unsigned_abs() > limit {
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
            out[..n].fill(0.0);
            self.gap -= n as Frame;
            n
        } else {
            let n = out.len().min(self.pending.len() - self.offset);
            out[..n].copy_from_slice(&self.pending[self.offset..self.offset + n]);
            self.offset += n;
            n
        };
        self.position += n as Frame;
        if self.position > limit {
            return Err(Error::TooLarge("时长超过 12 小时".into()));
        }
        Ok(n)
    }
}

/// 一条音轨的 16 kHz PCM。
struct Track16k {
    timeline: Timeline,
    resampler: Option<audio_file::Resampler>,
    cancel: Cancel,
    position: Frame,
    scratch: Vec<f32>,
}

impl Track16k {
    fn new(source: Box<dyn Source>, cancel: Cancel) -> Result<Self, Error> {
        let rate = source.rate();
        Ok(Self {
            resampler: (rate != RATE)
                .then(|| audio_file::Resampler::new(rate))
                .transpose()?,
            timeline: Timeline {
                source,
                position: 0,
                gap: 0,
                pending: Vec::new(),
                offset: 0,
                ended: false,
            },
            cancel,
            position: 0,
            scratch: Vec::new(),
        })
    }
}

impl Pcm for Track16k {
    fn origin(&self) -> Origin {
        self.timeline.source.origin()
    }

    fn read(&mut self, out: &mut [i16]) -> Result<usize, Error> {
        self.cancel.check()?;
        let left = self
            .timeline
            .source
            .length()
            .map_or(Frame::MAX, |n| n.saturating_sub(self.position));
        let want = (out.len().min(16384) as Frame).min(left) as usize;
        if want == 0 {
            return Ok(0);
        }
        self.scratch.resize(want, 0.0);
        let Self {
            timeline,
            resampler,
            cancel,
            scratch,
            ..
        } = self;
        let mut n = match resampler {
            Some(resampler) => resampler.read(scratch, &mut |buf| timeline.read(buf, cancel))?,
            None => timeline.read(scratch, cancel)?,
        };
        if n == 0 && left != Frame::MAX {
            // 重采样取整，结尾可能差一两帧。
            scratch.fill(0.0);
            n = want;
        }
        for (to, from) in out.iter_mut().zip(&scratch[..n]) {
            *to = (f64::from(*from) * 32768.0).round() as i16;
        }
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
        blocks: std::vec::IntoIter<Block>,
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
        fn next(&mut self) -> Result<Option<Block>, Error> {
            Ok(self.blocks.next())
        }
    }

    #[test]
    fn gaps_overlaps_and_rounding_use_absolute_timestamps() {
        for chunk in [1, 7, 16384] {
            let source = Timestamped {
                blocks: vec![
                    (0, vec![1.0 / 32768.0; 4]),
                    (5, vec![2.0 / 32768.0; 4]),  // 一帧取整误差
                    (12, vec![3.0 / 32768.0; 4]), // 四帧空档
                    (14, vec![4.0 / 32768.0; 4]), // 两帧重叠
                    (18, vec![5.0 / 32768.0; 2]),
                ]
                .into_iter(),
            };
            let mut timeline = Track16k::new(Box::new(source), Cancel::new()).unwrap();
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
