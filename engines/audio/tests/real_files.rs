#![cfg(all(feature = "decode", target_os = "macos"))]
use engine_audio::{Cancel, decode, pcm::Pcm};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

fn root() -> PathBuf {
    std::env::var_os("ENGINE_AUDIO_LOCAL")
        .expect("ENGINE_AUDIO_LOCAL")
        .into()
}

fn drain(pcm: &mut dyn Pcm) -> u64 {
    let mut total = 0;
    let mut buf = [0; 16384];
    loop {
        let n = pcm.read(&mut buf).unwrap();
        if n == 0 {
            return total;
        }
        total += n as u64;
    }
}

fn slice(pcm: &mut dyn Pcm, count: usize) -> Vec<i16> {
    let mut samples = vec![0; count];
    let mut pos = 0;
    while pos < count {
        let n = pcm.read(&mut samples[pos..]).unwrap();
        assert!(n > 0);
        pos += n;
    }
    samples
}

fn wav_payload(path: &Path) -> (File, u64) {
    let mut file = File::open(path).unwrap();
    let mut head = [0; 12];
    file.read_exact(&mut head).unwrap();
    assert_eq!(&head[..4], b"RIFF");
    assert_eq!(&head[8..], b"WAVE");
    loop {
        let mut header = [0; 8];
        file.read_exact(&mut header).unwrap();
        let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as u64;
        if &header[..4] == b"data" {
            return (file, size / 2);
        }
        file.seek(SeekFrom::Current((size + size % 2) as i64))
            .unwrap();
    }
}

#[test]
#[ignore]
fn librivox_10() {
    librivox("calltoarms_10_lu_64kb.mp3");
}

#[test]
#[ignore]
fn librivox_11() {
    librivox("calltoarms_11_lu_64kb.mp3");
}

fn librivox(name: &str) {
    let root = root();
    let cancel = Cancel::new();

    let path = root.join("librivox").join(name);
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("reference.wav");
    let media = decode::info(&path, &cancel).unwrap();
    let mut pcm = decode::open(&path, 1, &cancel).unwrap();
    assert!(
        Command::new("/usr/bin/afconvert")
            .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
            .arg(&path)
            .arg(&reference)
            .status()
            .unwrap()
            .success()
    );
    let (_, frames) = wav_payload(&reference);
    let start = Instant::now();
    let mut at = 0;
    for pos in [16000, frames / 2, frames - 160000] {
        assert_eq!(pcm.skip(pos - at, &cancel).unwrap(), pos - at);
        let a = slice(&mut *pcm, 16000);
        at = pos + 16000;
        let mut bytes = vec![0u8; (16000 + 200) * 2];
        let (mut raw, _) = wav_payload(&reference);
        raw.seek(SeekFrom::Current(((pos - 100) * 2) as i64))
            .unwrap();
        raw.read_exact(&mut bytes).unwrap();
        let b: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| i16::from_le_bytes(*v))
            .collect();
        let lag = (-100i32..=100)
            .max_by_key(|&lag| {
                a.iter()
                    .zip(&b[(lag + 100) as usize..])
                    .map(|(&x, &y)| i64::from(x) * i64::from(y))
                    .sum::<i64>()
            })
            .unwrap();
        eprintln!("{name} at {pos}: lag {lag}");
        assert!(lag.abs() <= 1);
    }
    let total = at + drain(&mut *pcm);
    eprintln!(
        "{name}: {} ms, {total} frames, {:?}, {:.2} 秒/小时",
        media.duration_ms,
        start.elapsed(),
        start.elapsed().as_secs_f64() * 3600000.0 / media.duration_ms as f64
    );
    assert!(total.abs_diff(frames) <= 1);
}

#[test]
#[ignore]
fn sintel() {
    // 音画交错的 AAC 48 kHz：每块不是 3 的倍数个包，系统直接出 16 kHz 时每三块多一帧，52 秒漂 70 帧。
    let root = root();
    let cancel = Cancel::new();
    let path = root.join("video/sintel_trailer-1080p.mp4");
    assert!(decode::info(&path, &cancel).unwrap().video);
    let mut pcm = decode::open(&path, 1, &cancel).unwrap();
    let ours = slice(&mut *pcm, 830_443);
    assert_eq!(drain(&mut *pcm), 0);
    let dir = tempfile::tempdir().unwrap();
    let reference = dir.path().join("reference.wav");
    assert!(
        Command::new("/usr/bin/afconvert")
            .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
            .arg(&path)
            .arg(&reference)
            .status()
            .unwrap()
            .success()
    );
    let mut pcm = decode::open(&reference, 1, &cancel).unwrap();
    let theirs = slice(&mut *pcm, 830_443);
    for second in [2usize, 20, 38, 50] {
        let at = second * 16000;
        let lag = (-100i64..=100)
            .max_by_key(|shift| {
                let other = &theirs[(at as i64 + shift) as usize..][..8000];
                ours[at..at + 8000]
                    .iter()
                    .zip(other)
                    .map(|(&a, &b)| i64::from(a) * i64::from(b))
                    .sum::<i64>()
            })
            .unwrap();
        assert!(lag.abs() <= 1, "第 {second} 秒偏 {lag} 帧");
    }
}

#[test]
#[ignore]
fn aishell() {
    let root = root();
    let cancel = Cancel::new();
    let path = root.join("aishell4/S_R004S03C01.flac");
    let media = decode::info(&path, &cancel).unwrap();
    assert_eq!(media.channels, 8);
    let start = Instant::now();
    let mut pcm = decode::open(&path, 1, &cancel).unwrap();
    assert_eq!(drain(&mut *pcm), 37_233_904);
    eprintln!("AISHELL: {:?}", start.elapsed());
}

#[test]
#[ignore]
fn ami() {
    let root = root();
    let cancel = Cancel::new();
    let path = root.join("ami/EN2001b.Mix-Headset.wav");
    let (mut raw, frames) = wav_payload(&path);
    let start = Instant::now();
    let mut pcm = decode::open(&path, 1, &cancel).unwrap();
    let mut buf = [0i16; 16384];
    let mut bytes = [0u8; 32768];
    let mut read = 0;
    loop {
        let n = pcm.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        raw.read_exact(&mut bytes[..n * 2]).unwrap();
        assert!(
            buf[..n]
                .iter()
                .zip(bytes[..n * 2].as_chunks::<2>().0.iter())
                .all(|(&s, b)| s == i16::from_le_bytes([b[0], b[1]]))
        );
        read += n as u64;
    }
    assert_eq!(read, frames);
    eprintln!("AMI: {frames} frames, {:?}", start.elapsed());
}
