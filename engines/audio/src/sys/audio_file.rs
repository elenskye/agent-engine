//! AudioToolbox 的流式解码、编码，保留原声道数后求平均。
use crate::{
    Error,
    decode::{
        Format, Media, Track,
        mac::{Block, Source, check_duration},
    },
    time::{Origin, RATE},
};
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType, CFURL};
use std::{
    collections::BTreeMap,
    mem::size_of,
    path::Path,
    ptr::{self, NonNull},
};

fn check(status: i32) -> Result<(), Error> {
    if status == 0 {
        Ok(())
    } else {
        Err(Error::NotAudio("AudioToolbox 不能读写这份音频".into()))
    }
}

fn pcm_format(rate: u32, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate as f64,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
        mBytesPerPacket: channels * 2,
        mFramesPerPacket: 1,
        mBytesPerFrame: channels * 2,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 16,
        mReserved: 0,
    }
}

pub(crate) fn codec(id: u32) -> String {
    match &id.to_be_bytes() {
        b"lpcm" => "pcm".into(),
        b"aac " => "aac".into(),
        b".mp3" => "mp3".into(),
        b"flac" => "flac".into(),
        b"alac" => "alac".into(),
        other => String::from_utf8_lossy(other).trim().to_owned(),
    }
}

/// 合声道，保留浮点；取整为 i16 由解码层最后统一做，避免系统整数抖动。
pub(crate) fn mono(samples: &[f32], channels: usize) -> Vec<f32> {
    samples
        .chunks_exact(channels)
        .map(|frame| (frame.iter().map(|&s| f64::from(s)).sum::<f64>() / channels as f64) as f32)
        .collect()
}

struct File(ExtAudioFileRef);
impl Drop for File {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 句柄归 self 所有，只释放一次。
            unsafe {
                ExtAudioFileDispose(self.0);
            }
        }
    }
}

impl File {
    fn open(path: &Path) -> Result<Self, Error> {
        let url =
            CFURL::from_file_path(path).ok_or_else(|| Error::NotAudio("路径不合法".into()))?;
        let mut raw = ptr::null_mut();
        // SAFETY: URL 和输出指针在调用期间有效，返回句柄由本对象持有。
        check(unsafe { ExtAudioFileOpenURL(&url, NonNull::from(&mut raw)) })?;
        Ok(Self(raw))
    }

    fn get<T: Copy>(&self, property: u32, mut value: T) -> Result<T, Error> {
        let mut size = size_of::<T>() as u32;
        // SAFETY: 调用处使用已知的属性类型，缓冲区与大小对应。
        check(unsafe {
            ExtAudioFileGetProperty(
                self.0,
                property,
                NonNull::from(&mut size),
                NonNull::from(&mut value).cast(),
            )
        })?;
        Ok(value)
    }

    fn set<T>(&self, property: u32, value: &T) -> Result<(), Error> {
        // SAFETY: 调用处使用属性声明的类型，指针在调用期间有效。
        check(unsafe {
            ExtAudioFileSetProperty(
                self.0,
                property,
                size_of::<T>() as u32,
                NonNull::from(value).cast(),
            )
        })
    }

    fn packet_table(&self) -> Option<AudioFilePacketTableInfo> {
        let id: AudioFileID = self
            .get(kExtAudioFileProperty_AudioFile, ptr::null_mut())
            .ok()?;
        let mut table = AudioFilePacketTableInfo {
            mNumberValidFrames: 0,
            mPrimingFrames: 0,
            mRemainderFrames: 0,
        };
        let mut size = size_of::<AudioFilePacketTableInfo>() as u32;
        // SAFETY: id 借用 self，PacketTableInfo 的输出类型与缓冲大小相符。
        let status = unsafe {
            AudioFileGetProperty(
                id,
                kAudioFilePropertyPacketTableInfo,
                NonNull::from(&mut size),
                NonNull::from(&mut table).cast(),
            )
        };
        (status == 0).then_some(table)
    }

    fn track(&self) -> Result<Track, Error> {
        let af = self.get(kExtAudioFileProperty_FileDataFormat, pcm_format(RATE, 1))?;
        let frames = self.get(kExtAudioFileProperty_FileLengthFrames, 0i64)?;
        let frames = self
            .packet_table()
            .map(|table| table.mNumberValidFrames)
            .filter(|&n| n > 0)
            .unwrap_or(frames);
        if frames <= 0
            || !af.mSampleRate.is_finite()
            || af.mSampleRate < 1.0
            || af.mChannelsPerFrame == 0
            || af.mChannelsPerFrame > 256
        {
            return Err(Error::NotAudio("音轨格式不合法".into()));
        }
        let duration_ms = (frames as f64 / af.mSampleRate * 1000.0).round() as u64;
        check_duration(duration_ms)?;
        let file: AudioFileID = self.get(kExtAudioFileProperty_AudioFile, ptr::null_mut())?;
        let mut bitrate = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: AudioFileID 借用 self，BitRate 为 UInt32。
        let status = unsafe {
            AudioFileGetProperty(
                file,
                kAudioFilePropertyBitRate,
                NonNull::from(&mut size),
                NonNull::from(&mut bitrate).cast(),
            )
        };
        Ok(Track {
            n: 1,
            codec: codec(af.mFormatID),
            sample_rate: af.mSampleRate.round() as u32,
            channels: af.mChannelsPerFrame,
            bitrate: (status == 0 && bitrate > 0).then_some(bitrate),
            language: None,
            start_ms: 0,
            duration_ms,
        })
    }
}

pub(crate) fn info(path: &Path) -> Result<Media, Error> {
    let file = File::open(path)?;
    let track = file.track()?;
    let id: AudioFileID = file.get(kExtAudioFileProperty_AudioFile, ptr::null_mut())?;
    let mut dictionary: *mut CFDictionary<CFType, CFType> = ptr::null_mut();
    let mut size = size_of::<*mut CFDictionary<CFType, CFType>>() as u32;
    // SAFETY: InfoDictionary 返回拥有的 CFDictionaryRef，输出缓冲大小按指针计算。
    let status = unsafe {
        AudioFileGetProperty(
            id,
            kAudioFilePropertyInfoDictionary,
            NonNull::from(&mut size),
            NonNull::from(&mut dictionary).cast(),
        )
    };
    let mut metadata = BTreeMap::new();
    if status == 0
        && let Some(dictionary) = NonNull::new(dictionary)
    {
        // SAFETY: 成功取得的字典由调用者释放，其内容是 CF 对象；按运行时类型取字符串。
        let dictionary = unsafe { CFRetained::from_raw(dictionary) };
        let (keys, values) = dictionary.to_vecs();
        for (key, value) in keys.into_iter().zip(values) {
            if let (Some(key), Some(value)) = (
                key.downcast_ref::<CFString>(),
                value.downcast_ref::<CFString>(),
            ) {
                metadata.insert(
                    key.to_string().to_lowercase(),
                    value.to_string().chars().take(4096).collect(),
                );
            }
        }
    }
    Ok(Media {
        duration_ms: track.duration_ms,
        codec: track.codec.clone(),
        sample_rate: track.sample_rate,
        channels: track.channels,
        bitrate: track.bitrate,
        video: false,
        tracks: vec![track],
        metadata,
        chapters: Vec::new(),
    })
}

pub(crate) fn priming(path: &Path) -> Result<i32, Error> {
    File::open(path)?
        .packet_table()
        .map(|table| table.mPrimingFrames)
        .ok_or_else(|| Error::Internal("系统未交回 AAC 编码延迟".into()))
}

pub(crate) struct Reader {
    file: File,
    channels: u32,
    position: i64,
    buffer: Vec<f32>,
}

impl Reader {
    pub(crate) fn open(path: &Path, track: u32) -> Result<Self, Error> {
        let file = File::open(path)?;
        let desc = file.track()?;
        if track != 1 {
            return Err(Error::NoAudioTrack(1));
        }
        let mut client = pcm_format(RATE, desc.channels);
        client.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked;
        client.mBitsPerChannel = 32;
        client.mBytesPerFrame = desc.channels * 4;
        client.mBytesPerPacket = client.mBytesPerFrame;
        file.set(kExtAudioFileProperty_ClientDataFormat, &client)?;
        if desc.channels > 2 {
            let mut size = 0u32;
            let mut writable = 0;
            // SAFETY: 属性的大小与是否可写均为系统输出，句柄有效。
            let status = unsafe {
                ExtAudioFileGetPropertyInfo(
                    file.0,
                    kExtAudioFileProperty_FileChannelLayout,
                    &mut size,
                    &mut writable,
                )
            };
            if status == 0 && size > 0 {
                // AudioChannelLayout 内为 32 位字段，使用 u32 缓冲保证对齐。
                let mut layout = vec![0u32; (size as usize).div_ceil(4)];
                // SAFETY: 按系统返回的大小分配并读出布局，再原样交给客户格式。
                unsafe {
                    check(ExtAudioFileGetProperty(
                        file.0,
                        kExtAudioFileProperty_FileChannelLayout,
                        NonNull::from(&mut size),
                        NonNull::new(layout.as_mut_ptr().cast()).unwrap(),
                    ))?;
                    check(ExtAudioFileSetProperty(
                        file.0,
                        kExtAudioFileProperty_ClientChannelLayout,
                        size,
                        NonNull::new(layout.as_mut_ptr().cast()).unwrap(),
                    ))?;
                }
            }
        }
        Ok(Self {
            file,
            channels: desc.channels,
            position: 0,
            buffer: vec![0.0; 4096 * desc.channels as usize],
        })
    }
}

impl Source for Reader {
    fn origin(&self) -> Origin {
        Origin::ZERO
    }
    fn next(&mut self) -> Result<Option<Block>, Error> {
        let mut frames = 4096u32;
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: self.channels,
                mDataByteSize: (self.buffer.len() * 4) as u32,
                mData: self.buffer.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: 交错缓冲区可容纳 frames × channels 个 f32。
        check(unsafe {
            ExtAudioFileRead(
                self.file.0,
                NonNull::from(&mut frames),
                NonNull::from(&mut list),
            )
        })?;
        if frames == 0 {
            return Ok(None);
        }
        let start = self.position;
        self.position += i64::from(frames);
        Ok(Some((
            start,
            mono(
                &self.buffer[..frames as usize * self.channels as usize],
                self.channels as usize,
            ),
        )))
    }
}

fn float_mono(rate: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4,
        mBytesPerFrame: 4,
        mBitsPerChannel: 32,
        ..pcm_format(rate, 1)
    }
}

/// 把一条连续的单声道浮点流重采样到 16 kHz。默认的起步方式不带延迟，第 0 帧对第 0 帧。
pub(crate) struct Resampler {
    converter: AudioConverterRef,
    buffer: Vec<f32>,
}

/// 往缓冲里填源采样率的帧，交回填了几帧，0 是完了。
type Pull<'a> = &'a mut dyn FnMut(&mut [f32]) -> Result<usize, Error>;

struct Feed<'a> {
    pull: Pull<'a>,
    buffer: &'a mut [f32],
    error: Option<Error>,
}

/// 系统要数据时的回调；`user` 是 [`Resampler::read`] 栈上的 [`Feed`]。
unsafe extern "C-unwind" fn feed(
    _: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    _: *mut *mut AudioStreamPacketDescription,
    user: *mut std::ffi::c_void,
) -> i32 {
    // SAFETY: 回调只在 read 的那次同步调用里发生，Feed 仍在它的栈上，没有别的引用；
    // packets 和 data 由系统给出，单声道只有一个缓冲。
    unsafe {
        let feed = &mut *user.cast::<Feed<'_>>();
        let want = (packets.read() as usize).min(feed.buffer.len());
        let n = match (feed.pull)(&mut feed.buffer[..want]) {
            Ok(n) => n,
            Err(e) => {
                feed.error = Some(e);
                packets.write(0);
                return -1;
            }
        };
        packets.write(n as u32);
        let buffer = &mut (*data.as_ptr()).mBuffers[0];
        buffer.mNumberChannels = 1;
        buffer.mDataByteSize = (n * 4) as u32;
        buffer.mData = feed.buffer.as_mut_ptr().cast();
        0
    }
}

impl Resampler {
    pub(crate) fn new(rate: u32) -> Result<Self, Error> {
        let (mut from, mut to) = (float_mono(rate), float_mono(RATE));
        let mut converter: AudioConverterRef = ptr::null_mut();
        // SAFETY: 格式和输出指针在调用期间有效，返回的转换器归本对象所有。
        check(unsafe {
            AudioConverterNew(
                NonNull::from(&mut from),
                NonNull::from(&mut to),
                NonNull::from(&mut converter),
            )
        })?;
        Ok(Self {
            converter,
            buffer: vec![0.0; 16384],
        })
    }

    pub(crate) fn read(&mut self, out: &mut [f32], pull: Pull<'_>) -> Result<usize, Error> {
        let mut frames = out.len() as u32;
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: frames * 4,
                mData: out.as_mut_ptr().cast(),
            }],
        };
        let mut user = Feed {
            pull,
            buffer: &mut self.buffer,
            error: None,
        };
        // SAFETY: 输出缓冲容纳 frames 个 f32；回调同步发生，user 活到调用结束。
        let status = unsafe {
            AudioConverterFillComplexBuffer(
                self.converter,
                Some(feed),
                (&raw mut user).cast(),
                NonNull::from(&mut frames),
                NonNull::from(&mut list),
                ptr::null_mut(),
            )
        };
        if let Some(e) = user.error {
            return Err(e);
        }
        check(status)?;
        Ok(frames as usize)
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        // SAFETY: 转换器归本对象所有，只释放一次。
        unsafe {
            AudioConverterDispose(self.converter);
        }
    }
}

pub(crate) struct Writer(File);
impl Writer {
    pub(crate) fn create(path: &Path, format: Format) -> Result<Self, Error> {
        let url =
            CFURL::from_file_path(path).ok_or_else(|| Error::BadArgs("输出路径不合法".into()))?;
        let mut raw = ptr::null_mut();
        let mut desc = pcm_format(RATE, 1);
        let file_type = if format == Format::M4a {
            desc.mFormatID = kAudioFormatMPEG4AAC;
            desc.mFormatFlags = 0;
            desc.mFramesPerPacket = 1024;
            desc.mBytesPerPacket = 0;
            desc.mBytesPerFrame = 0;
            desc.mBitsPerChannel = 0;
            kAudioFileM4AType
        } else {
            kAudioFileWAVEType
        };
        // SAFETY: URL、格式与输出指针有效，单声道不需额外布局。
        check(unsafe {
            ExtAudioFileCreateWithURL(
                &url,
                file_type,
                NonNull::from(&mut desc),
                ptr::null(),
                0,
                NonNull::from(&mut raw),
            )
        })?;
        let file = File(raw);
        let configure = (|| {
            file.set(kExtAudioFileProperty_ClientDataFormat, &pcm_format(RATE, 1))?;
            if format == Format::M4a {
                let converter: AudioConverterRef =
                    file.get(kExtAudioFileProperty_AudioConverter, ptr::null_mut())?;
                let bitrate = 48_000u32;
                // SAFETY: 转换器归 file 所有，码率为 UInt32。
                check(unsafe {
                    AudioConverterSetProperty(
                        converter,
                        kAudioConverterEncodeBitRate,
                        size_of::<u32>() as u32,
                        NonNull::from(&bitrate).cast(),
                    )
                })?;
                // 码率变更后按 ExtendedAudioFile 的要求同步输出文件格式。
                file.set(
                    kExtAudioFileProperty_ConverterConfig,
                    &ptr::null::<CFType>(),
                )?;
            }
            Ok(())
        })();
        if let Err(err) = configure {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(err);
        }
        Ok(Self(file))
    }

    pub(crate) fn write(&mut self, samples: &[i16]) -> Result<(), Error> {
        let list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: (samples.len() * 2) as u32,
                mData: samples.as_ptr().cast_mut().cast(),
            }],
        };
        // SAFETY: 缓冲区容纳全部单声道样本，同步写入期间借用。
        check(unsafe { ExtAudioFileWrite(self.0.0, samples.len() as u32, NonNull::from(&list)) })
    }

    pub(crate) fn finish(mut self) -> Result<(), Error> {
        let raw = std::mem::replace(&mut self.0.0, ptr::null_mut());
        // SAFETY: 句柄归本对象所有，只完成一次。
        check(unsafe { ExtAudioFileDispose(raw) })
    }
}
