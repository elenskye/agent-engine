//! 现编测试样本。
use crate::{
    Cancel, Error,
    plan::{Params, Plan},
    store::{self, Finished, Settings, Store, Transcript},
    time::{Origin, RATE},
    transcript::{Precision, Segment},
};
#[cfg(target_os = "macos")]
use crate::{
    decode::{self, Format},
    pcm::Memory,
};
use std::{fs, io::Write, path::Path};

/// 小段 PCM WAV，支持生成不同采样率和声道数的核对样本。
pub fn wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) -> Result<(), Error> {
    let bytes = (samples.len() * 2) as u32;
    let mut file = fs::File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(bytes + 36).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&rate.to_le_bytes())?;
    file.write_all(&(rate * channels as u32 * 2).to_le_bytes())?;
    file.write_all(&(channels * 2).to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&bytes.to_le_bytes())?;
    for sample in samples {
        file.write_all(&sample.to_le_bytes())?;
    }
    Ok(())
}

/// 每个滴声中心位置（毫秒），使用有窗短脉冲避免 AAC 瞬态失真。
pub const BEEPS_MS: [u32; 4] = [1000, 3250, 6000, 9000];

pub fn beeps(rate: u32, channels: u16, times: &[u32]) -> Vec<i16> {
    let mut result = vec![0; rate as usize * 12 * channels as usize];
    for ms in times {
        let center = rate as usize * *ms as usize / 1000;
        let radius = (rate / 200) as usize;
        for i in center - radius..center + radius {
            let x = (i as f64 - center as f64) / radius as f64;
            let v = (18000.0 * (1.0 - x * x).powi(2) * (x * 20.0).cos()) as i16;
            for c in 0..channels as usize {
                result[i * channels as usize + c] = v;
            }
        }
    }
    result
}

#[cfg(target_os = "macos")]
pub fn generate(out: &Path) -> Result<(), Error> {
    subtitles(out)?;
    let cancel = Cancel::new();
    for (rate, channels) in [(44100, 2), (48000, 1), (8000, 1), (16000, 1)] {
        wav(
            &out.join(format!("beeps-{rate}.wav")),
            rate,
            channels,
            &beeps(rate, channels, &BEEPS_MS),
        )?;
    }
    two_tracks(out)?;
    dialogues(out)?;
    let samples = beeps(RATE, 1, &BEEPS_MS);
    let m4a = out.join("beeps.m4a");
    if m4a.exists() {
        fs::remove_file(&m4a)?;
    }
    decode::export(
        &mut Memory::new(&samples, Origin::ZERO),
        0..samples.len() as u64,
        Format::M4a,
        &m4a,
        &cancel,
    )?;
    Ok(())
}

/// 生成 30 秒中英文对话的 WAV 样本。
#[cfg(target_os = "macos")]
pub fn dialogues(out: &Path) -> Result<(), Error> {
    fs::create_dir_all(out)?;
    let cancel = Cancel::new();
    for (lang, data) in [
        (
            "zh",
            include_bytes!("../../samples/zh-dialog.m4a").as_slice(),
        ),
        (
            "en",
            include_bytes!("../../samples/en-dialog.m4a").as_slice(),
        ),
    ] {
        let input = out.join(format!("{lang}-dialog.m4a"));
        fs::write(&input, data)?;
        let mut pcm = decode::open(&input, 1, &cancel)?;
        let mut samples = vec![0; 30 * RATE as usize];
        let mut pos = 0;
        while pos < samples.len() {
            let n = pcm.read(&mut samples[pos..])?;
            if n == 0 {
                break;
            }
            pos += n;
        }
        wav(&out.join(format!("dialogue-{lang}.wav")), RATE, 1, &samples)?;
    }
    Ok(())
}

/// 两条 PCM 音轨，第一条有空白剪辑。
#[cfg(target_os = "macos")]
pub fn two_tracks(out: &Path) -> Result<(), Error> {
    fs::create_dir_all(out)?;
    wav(
        &out.join("beeps-16000.wav"),
        RATE,
        1,
        &beeps(RATE, 1, &BEEPS_MS),
    )?;
    wav(
        &out.join("other.wav"),
        RATE,
        1,
        &beeps(RATE, 1, &[2000, 4000, 8000]),
    )?;
    let mov = out.join("two-tracks.mov");
    if mov.exists() {
        fs::remove_file(&mov)?;
    }
    crate::sys::asset::two_tracks(&out.join("beeps-16000.wav"), &out.join("other.wav"), &mov)
}

/// 字幕样本，各平台可生成。
pub fn subtitles(out: &Path) -> Result<(), Error> {
    fs::create_dir_all(out)?;
    for (name, bytes) in [
        ("dialogue.vtt", include_bytes!("dialogue.vtt").as_slice()),
        ("dialogue.srt", include_bytes!("dialogue.srt").as_slice()),
        (
            "dialogue-gbk.srt",
            include_bytes!("dialogue-gbk.srt").as_slice(),
        ),
    ] {
        fs::write(out.join(name), bytes)?;
    }
    Ok(())
}

/// 直接写入模拟完成稿，用于测试读取、找字和清理。
pub fn fake_transcript(
    store: &Store,
    path: &Path,
    segments: Vec<Segment>,
) -> Result<Finished, Error> {
    let recording = store::fingerprint_file(path, &Cancel::new())?;
    let speakers = segments
        .iter()
        .filter_map(|s| s.speaker.as_deref())
        .collect::<std::collections::BTreeSet<_>>()
        .len() as u32;
    let duration = segments.iter().map(|s| s.end_ms).max().unwrap_or(0);
    let frames = duration * u64::from(RATE) / 1000;
    store.save_track(
        &recording,
        1,
        store::Track {
            origin: Origin::ZERO,
            frames,
        },
    )?;
    let settings = Settings {
        recording,
        route: "local".into(),
        model: "fake".into(),
        region: None,
        language: None,
        track: 1,
        range: None,
        speakers: speakers > 0,
        speaker_count: None,
    };
    let plan = Plan {
        version: crate::plan::VERSION,
        vad: "fake".into(),
        params: Params::DEFAULT,
        origin: Origin::ZERO,
        range: [0, frames],
        pieces: vec![],
    };
    let mut work = store.begin(&settings)?;
    let draft = work.create(&plan, Precision::Sentence, store::Source::read(path)?)?;
    let transcript = Transcript::from_state(draft.state(), segments, speakers);
    draft.finish(&transcript, speakers)
}
