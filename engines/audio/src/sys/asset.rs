//! AVFoundation 按原媒体时间线抽取指定音轨。
#![allow(deprecated)] // 同步接口供引擎的阻塞调用使用。

use super::audio_file::{codec, mono};
use crate::{
    Cancel, Error,
    decode::{
        Chapter, Media, Track,
        mac::{Block, Source, check_duration},
    },
    time::{Frame, Origin, RATE},
};
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_av_foundation::*;
use objc2_core_audio_types::{
    AudioStreamBasicDescription, kAudioFormatFlagIsFloat, kAudioFormatLinearPCM,
};
use objc2_core_media::*;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};
use std::{collections::BTreeMap, path::Path, ptr::NonNull};

fn failed() -> Error {
    Error::NotAudio("系统无法读取媒体".into())
}

fn time(t: CMTime) -> Result<Origin, Error> {
    if t.timescale <= 0
        || !t.flags.contains(CMTimeFlags::Valid)
        || t.flags.intersects(CMTimeFlags::ImpliedValueFlagsMask)
    {
        return Err(failed());
    }
    if i128::from(t.value).abs() * 1000
        > i128::from(crate::limits::MAX_DURATION_MS) * i128::from(t.timescale)
    {
        return Err(Error::TooLarge("媒体时间超过 12 小时".into()));
    }
    Ok(Origin {
        num: t.value,
        den: t.timescale as u32,
    })
}

fn relative(t: Origin, origin: Origin, units: u32) -> i64 {
    let den = i128::from(t.den) * i128::from(origin.den);
    let num = (i128::from(t.num) * i128::from(origin.den)
        - i128::from(origin.num) * i128::from(t.den))
        * i128::from(units);
    ((num + den / 2).div_euclid(den)) as i64
}

fn asset(path: &Path) -> Result<Retained<AVURLAsset>, Error> {
    let path = path.to_str().ok_or_else(failed)?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let precise = NSNumber::numberWithBool(true);
    let restrictions =
        NSNumber::numberWithUnsignedInteger(AVAssetReferenceRestrictions::ForbidAll.0);
    // SAFETY: 本地文件 URL，选项为规定的键与 NSNumber 值。
    let asset = unsafe {
        let keys = [
            AVURLAssetPreferPreciseDurationAndTimingKey,
            AVURLAssetReferenceRestrictionsKey,
        ];
        let values: [&AnyObject; 2] = [&precise, &restrictions];
        let options = NSDictionary::from_slices(&keys, &values);
        AVURLAsset::URLAssetWithURL_options(&url, Some(&options))
    };
    // SAFETY: asset 仍有效。
    if unsafe { asset.hasProtectedContent() } {
        return Err(Error::NotAudio("文件有 DRM 加密".into()));
    }
    Ok(asset)
}

fn tracks(asset: &AVAsset) -> Result<Retained<NSArray<AVAssetTrack>>, Error> {
    // SAFETY: asset 有效，媒体类型为系统常量。
    let tracks = unsafe { asset.tracksWithMediaType(AVMediaTypeAudio.ok_or_else(failed)?) };
    if tracks.is_empty() {
        // SAFETY: asset 有效，视频类型为系统常量。
        let video = unsafe { asset.tracksWithMediaType(AVMediaTypeVideo.ok_or_else(failed)?) };
        return Err(if video.is_empty() {
            failed()
        } else {
            Error::NoAudioTrack(0)
        });
    }
    Ok(tracks)
}

fn format(track: &AVAssetTrack) -> Result<AudioStreamBasicDescription, Error> {
    // SAFETY: 音轨的 formatDescriptions 中均为 CMFormatDescription 对象。
    let formats = unsafe { track.formatDescriptions() };
    let first = formats.firstObject().ok_or_else(failed)?;
    // SAFETY: first 为音频 CMFormatDescription，由数组和 first 持有。
    let desc = unsafe { &*Retained::as_ptr(&first).cast::<CMFormatDescription>() };
    // SAFETY: desc 有效，ASBD 借用其内存。
    let format = unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(desc).as_ref() }
        .ok_or_else(failed)?;
    if format.mChannelsPerFrame == 0
        || format.mChannelsPerFrame > 256
        || !format.mSampleRate.is_finite()
        || format.mSampleRate < 1.0
    {
        return Err(failed());
    }
    Ok(*format)
}

/// 前导空剪辑代表音轨在媒体中的起点，内部空剪辑保留在音轨长度内。
fn bounds(track: &AVAssetTrack) -> Result<(Origin, Origin), Error> {
    // SAFETY: track 有效，映射和时间范围均由系统提供。
    unsafe {
        let range = track.timeRange();
        let mut start = range.start;
        for segment in track.segments().iter() {
            if !segment.isEmpty() {
                start = segment.timeMapping().target.start;
                break;
            }
        }
        Ok((time(start)?, time(range.end())?))
    }
}

pub(crate) fn export_delay(path: &Path, priming: i32, frames: Frame) -> Result<Frame, Error> {
    autoreleasepool(|_| {
        let asset = asset(path)?;
        let track = tracks(&asset)?.objectAtIndex(0);
        // SAFETY: track 有效，非空剪辑映射媒体时间与播放时间。
        let (source_start, target_start) = unsafe {
            let segments = track.segments();
            let segment = segments.iter().find(|s| !s.isEmpty()).ok_or_else(failed)?;
            let mapping = segment.timeMapping();
            (time(mapping.source.start)?, time(mapping.target.start)?)
        };
        let trimmed = relative(source_start, Origin::ZERO, RATE);
        let leading = relative(target_start, Origin::ZERO, RATE).max(0);
        let delay = (i64::from(priming) - trimmed).max(0) + leading;
        // SAFETY: asset 有效，duration 为整个播放时间。
        let actual = relative(time(unsafe { asset.duration() })?, Origin::ZERO, RATE);
        if actual != frames as i64 + delay {
            return Err(Error::Internal("AAC 文件的播放时长与输入不一致".into()));
        }
        Ok(delay as Frame)
    })
}

fn track_info(track: &AVAssetTrack, n: u32) -> Result<Track, Error> {
    let format = format(track)?;
    // SAFETY: track 有效，同步读属性。
    let (bitrate, language) = unsafe { (track.estimatedDataRate(), track.languageCode()) };
    let (start, end) = bounds(track)?;
    let duration_ms = relative(end, start, 1000).max(0) as u64;
    check_duration(duration_ms)?;
    Ok(Track {
        n,
        codec: codec(format.mFormatID),
        sample_rate: format.mSampleRate.round() as u32,
        channels: format.mChannelsPerFrame,
        bitrate: (bitrate > 0.0).then_some(bitrate as u32),
        language: language.map(|s| s.to_string()),
        start_ms: start.ms(0),
        duration_ms,
    })
}

pub(crate) fn info(path: &Path, cancel: &Cancel) -> Result<Media, Error> {
    autoreleasepool(|_| {
        let asset = asset(path)?;
        let tracks = tracks(&asset)?;
        // SAFETY: asset 有效，按标准媒体类型查询元数据。
        let (duration, video, items, groups) = unsafe {
            (
                asset.duration(),
                !asset
                    .tracksWithMediaType(AVMediaTypeVideo.ok_or_else(failed)?)
                    .is_empty(),
                asset.commonMetadata(),
                asset
                    .availableChapterLocales()
                    .firstObject()
                    .map(|locale| {
                        asset.chapterMetadataGroupsWithTitleLocale_containingItemsWithCommonKeys(
                            &locale, None,
                        )
                    })
                    .unwrap_or_else(NSArray::new),
            )
        };
        let duration_ms = time(duration)?.ms(0);
        check_duration(duration_ms)?;
        let mut result = Vec::new();
        for (i, track) in tracks.iter().enumerate() {
            cancel.check()?;
            result.push(track_info(&track, i as u32 + 1)?);
        }
        let mut metadata = BTreeMap::new();
        for item in items.iter() {
            // SAFETY: 元数据项有效，只取字符串值。
            if let (Some(key), Some(value)) = unsafe { (item.commonKey(), item.stringValue()) } {
                metadata.insert(
                    key.to_string().to_lowercase(),
                    value.to_string().chars().take(4096).collect(),
                );
            }
        }
        let mut chapters = Vec::new();
        for group in groups.iter() {
            cancel.check()?;
            // SAFETY: 元数据组有效。
            let (range, items) = unsafe { (group.timeRange(), group.items()) };
            for item in items.iter() {
                // SAFETY: 元数据项有效。
                if let Some(title) = unsafe { item.stringValue() } {
                    let start_ms = time(range.start)?.ms(0);
                    // SAFETY: range 来自当前元数据组。
                    let end_ms = time(unsafe { range.end() })?.ms(0);
                    chapters.push(Chapter {
                        title: title.to_string().chars().take(4096).collect(),
                        start_ms,
                        end_ms,
                    });
                    break;
                }
            }
        }
        let first = &result[0];
        Ok(Media {
            duration_ms,
            codec: first.codec.clone(),
            sample_rate: first.sample_rate,
            channels: first.channels,
            bitrate: first.bitrate,
            video,
            tracks: result,
            metadata,
            chapters,
        })
    })
}

pub(crate) struct Reader {
    reader: Retained<AVAssetReader>,
    output: Retained<AVAssetReaderTrackOutput>,
    origin: Origin,
    rate: u32,
    end: Frame,
    length: Frame,
    channels: usize,
}
impl Reader {
    pub(crate) fn open(path: &Path, n: u32, cancel: &Cancel) -> Result<Self, Error> {
        autoreleasepool(|_| {
            let asset = asset(path)?;
            let tracks = tracks(&asset)?;
            if n as usize > tracks.len() {
                return Err(Error::NoAudioTrack(tracks.len() as u32));
            }
            let track = tracks.objectAtIndex(n as usize - 1);
            let format = format(&track)?;
            // SAFETY: asset 和 track 有效，同步读属性。
            let duration = unsafe { asset.duration() };
            check_duration(time(duration)?.ms(0))?;
            let (origin, end_time) = bounds(&track)?;
            let rate = format.mSampleRate.round() as u32;
            let end = relative(end_time, origin, rate).max(0) as Frame;
            let length = relative(end_time, origin, RATE).max(0) as Frame;
            check_duration(relative(end_time, origin, 1000).max(0) as u64)?;
            cancel.check()?;
            let keys = [
                "AVFormatIDKey",
                "AVSampleRateKey",
                "AVNumberOfChannelsKey",
                "AVLinearPCMBitDepthKey",
                "AVLinearPCMIsFloatKey",
                "AVLinearPCMIsBigEndianKey",
                "AVLinearPCMIsNonInterleaved",
            ]
            .map(NSString::from_str);
            let values = [
                kAudioFormatLinearPCM as i32,
                rate as i32,
                format.mChannelsPerFrame as i32,
                32,
                1,
                0,
                0,
            ]
            .map(NSNumber::numberWithInt);
            let keys: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
            let values: Vec<&AnyObject> = values.iter().map(|n| &***n as &AnyObject).collect();
            let settings = NSDictionary::from_slices(&keys, &values);
            // SAFETY: track 属于同一 asset，输出为交错浮点 PCM。
            let (reader, output) = unsafe {
                let reader =
                    AVAssetReader::assetReaderWithAsset_error(&asset).map_err(|_| failed())?;
                let output =
                    AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                        &track,
                        Some(&settings),
                    );
                if !reader.canAddOutput(&output) {
                    return Err(failed());
                }
                reader.addOutput(&output);
                if !reader.startReading() {
                    return Err(failed());
                }
                (reader, output)
            };
            Ok(Self {
                reader,
                output,
                origin,
                rate,
                end,
                length,
                channels: format.mChannelsPerFrame as usize,
            })
        })
    }
}

impl Source for Reader {
    fn origin(&self) -> Origin {
        self.origin
    }
    fn rate(&self) -> u32 {
        self.rate
    }
    fn end(&self) -> Option<Frame> {
        Some(self.end)
    }
    fn length(&self) -> Option<Frame> {
        Some(self.length)
    }
    fn next(&mut self) -> Result<Option<Block>, Error> {
        autoreleasepool(|_| {
            // SAFETY: 输出已配置、reader 已启动，sample 在调用期间有效。
            let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
                // SAFETY: reader 有效。
                return if unsafe { self.reader.status() } == AVAssetReaderStatus::Completed {
                    Ok(None)
                } else {
                    Err(failed())
                };
            };
            // SAFETY: sample 有效，时间戳和格式归它所有。
            let (pts, frames, format, data) = unsafe {
                (
                    sample.presentation_time_stamp(),
                    sample.num_samples(),
                    sample.format_description(),
                    sample.data_buffer(),
                )
            };
            let format = format.ok_or_else(failed)?;
            // SAFETY: format 有效，ASBD 借用其内存。
            let af = unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(&format).as_ref() }
                .ok_or_else(failed)?;
            if af.mSampleRate != f64::from(self.rate)
                || af.mChannelsPerFrame as usize != self.channels
                || af.mBytesPerFrame != self.channels as u32 * 4
                || af.mFormatFlags & kAudioFormatFlagIsFloat == 0
                || frames < 0
            {
                return Err(failed());
            }
            let start = relative(time(pts)?, self.origin, self.rate);
            let frames =
                (frames as usize).min((self.end as i64).saturating_sub(start).max(0) as usize);
            if frames == 0 {
                return Ok(Some((start.min(self.end as i64), Vec::new())));
            }
            let mut samples = vec![0f32; frames * self.channels];
            let data = data.ok_or_else(failed)?;
            // SAFETY: 输出为紧密排列的小端 f32，目标缓冲区有足够字节。
            let status = unsafe {
                data.copy_data_bytes(
                    0,
                    samples.len() * 4,
                    NonNull::new(samples.as_mut_ptr().cast()).ok_or_else(failed)?,
                )
            };
            if status != 0 {
                return Err(failed());
            }
            Ok(Some((start, mono(&samples, self.channels))))
        })
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: reader 归本对象所有，取消以释放未结束的读取资源。
        unsafe {
            self.reader.cancelReading();
        }
    }
}

#[cfg(feature = "samples")]
pub(crate) fn two_tracks(a: &Path, b: &Path, out: &Path) -> Result<(), Error> {
    autoreleasepool(|_| {
        let a = asset(a)?;
        let b = asset(b)?;
        let a = tracks(&a)?.objectAtIndex(0);
        let b = tracks(&b)?.objectAtIndex(0);
        // SAFETY: 源音轨、时间范围、目标组合在导出期间均有效。
        unsafe {
            let composition = AVMutableComposition::composition();
            let audio = AVMediaTypeAudio.ok_or_else(failed)?;
            let first = composition
                .addMutableTrackWithMediaType_preferredTrackID(audio, 0)
                .ok_or_else(failed)?;
            let second = composition
                .addMutableTrackWithMediaType_preferredTrackID(audio, 0)
                .ok_or_else(failed)?;
            let section = |start, duration| CMTimeRange {
                start: CMTime::new(start, 1000),
                duration: CMTime::new(duration, 1000),
            };
            first
                .insertTimeRange_ofTrack_atTime_error(section(0, 4000), &a, CMTime::new(500, 1000))
                .map_err(|_| failed())?;
            first
                .insertTimeRange_ofTrack_atTime_error(
                    section(4000, 6000),
                    &a,
                    CMTime::new(6500, 1000),
                )
                .map_err(|_| failed())?;
            second
                .insertTimeRange_ofTrack_atTime_error(
                    section(0, 10000),
                    &b,
                    CMTime::new(1250, 1000),
                )
                .map_err(|_| failed())?;
            export_movie(&composition, out)
        }
    })
}

#[cfg(any(feature = "samples", test))]
fn export_movie(composition: &AVAsset, out: &Path) -> Result<(), Error> {
    use std::time::{Duration, Instant};
    // SAFETY: composition 及 URL 有效，完成回调由 session 持有直到导出结束。
    unsafe {
        let session = AVAssetExportSession::exportSessionWithAsset_presetName(
            composition,
            AVAssetExportPresetPassthrough,
        )
        .ok_or_else(failed)?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(out.to_str().ok_or_else(failed)?));
        session.setOutputURL(Some(&url));
        session.setOutputFileType(AVFileTypeQuickTimeMovie);
        let (send, receive) = std::sync::mpsc::channel();
        let completion = block2::RcBlock::new(move || {
            let _ = send.send(());
        });
        session.exportAsynchronouslyWithCompletionHandler(&completion);
        let start = Instant::now();
        while receive.recv_timeout(Duration::from_millis(100)).is_err() {
            if start.elapsed() > Duration::from_secs(30) {
                session.cancelExport();
                return Err(Error::Timeout("编 MOV 样本超时".into()));
            }
        }
        if session.status() != AVAssetExportSessionStatus::Completed {
            return Err(failed());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aac_existing_edit_removes_encoder_priming() {
        // say 合成后经系统编码器生成的固定样本，可在解码服务不可用时独立核对剪辑表。
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/en-dialog.m4a");
        let priming = super::super::audio_file::priming(&path).unwrap();
        assert_eq!(priming, 2112);
        assert_eq!(export_delay(&path, priming, 412459).unwrap(), 0);
    }

    #[test]
    #[ignore]
    fn video_without_audio() {
        let root = std::env::var_os("ENGINE_AUDIO_LOCAL").expect("ENGINE_AUDIO_LOCAL");
        let path = Path::new(&root).join("video/sintel_trailer-1080p.mp4");
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("only-video.mov");
        autoreleasepool(|_| {
            let asset = asset(&path).unwrap();
            // SAFETY: system 提供的媒体类型及视频音轨有效，组合只复制一秒视频。
            unsafe {
                let video = AVMediaTypeVideo.unwrap();
                let track = asset.tracksWithMediaType(video).objectAtIndex(0);
                let composition = AVMutableComposition::composition();
                let destination = composition
                    .addMutableTrackWithMediaType_preferredTrackID(video, 0)
                    .unwrap();
                let zero = CMTime::new(0, 1);
                destination
                    .insertTimeRange_ofTrack_atTime_error(
                        CMTimeRange {
                            start: zero,
                            duration: CMTime::new(1, 1),
                        },
                        &track,
                        zero,
                    )
                    .unwrap();
                export_movie(&composition, &out).unwrap();
            }
        });
        assert!(matches!(
            crate::decode::info(&out, &Cancel::new()),
            Err(Error::NoAudioTrack(0))
        ));
        assert!(matches!(
            crate::decode::open(&out, 1, &Cancel::new()),
            Err(Error::NoAudioTrack(0))
        ));
    }
}
