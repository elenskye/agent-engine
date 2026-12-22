#![cfg(all(feature = "samples", target_os = "macos"))]
use engine_audio::{
    Cancel, Error,
    decode::{self, Format},
    samples,
    time::RATE,
};
use std::{path::Path, process::Command};

fn read(path: &Path, track: u32, chunk: usize) -> Vec<i16> {
    let mut pcm = decode::open(path, track, &Cancel::new()).unwrap();
    let mut result = Vec::new();
    let mut buf = vec![0; chunk];
    loop {
        let n = pcm.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        result.extend_from_slice(&buf[..n]);
    }
    result
}

fn peak(samples: &[i16], expected: usize, tolerance: usize) {
    let radius = 1600;
    let (delta, amplitude) = samples[expected - radius..expected + radius]
        .iter()
        .enumerate()
        .max_by_key(|(_, x)| x.unsigned_abs())
        .unwrap();
    let offset = delta as i64 - radius as i64;
    eprintln!("脉冲 {expected}: 偏移 {offset} 帧");
    assert!(offset.unsigned_abs() <= tolerance as u64);
    assert!(amplitude.unsigned_abs() > 1000);
}

fn lag(a: &[i16], b: &[i16], from: usize, count: usize) -> i32 {
    (-100..=100)
        .max_by_key(|&shift| {
            a[from..from + count]
                .iter()
                .zip(&b[(from as i32 + shift) as usize..][..count])
                .map(|(&x, &y)| i64::from(x) * i64::from(y))
                .sum::<i64>()
        })
        .unwrap()
}

#[test]
fn wav_rates_and_chunks() {
    let dir = tempfile::tempdir().unwrap();
    for (rate, channels) in [(44100, 2), (48000, 1), (8000, 1), (16000, 1)] {
        let path = dir.path().join(format!("beeps-{rate}.wav"));
        samples::wav(
            &path,
            rate,
            channels,
            &samples::beeps(rate, channels, &samples::BEEPS_MS),
        )
        .unwrap();
        let media = decode::info(&path, &Cancel::new()).unwrap();
        assert_eq!(
            (media.sample_rate, media.channels, media.duration_ms),
            (rate, channels.into(), 12000)
        );
        let pcm = read(&path, 1, 16384);
        assert_eq!(pcm.len(), 12 * RATE as usize);
        assert_eq!(read(&path, 1, 1), pcm);
        assert_eq!(read(&path, 1, 7), pcm);
        for ms in samples::BEEPS_MS {
            peak(&pcm, ms as usize * 16, 32);
        }
        let ref_path = dir.path().join(format!("ref-{rate}.wav"));
        let status = Command::new("/usr/bin/afconvert")
            .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
            .arg(&path)
            .arg(&ref_path)
            .status()
            .unwrap();
        assert!(status.success());
        let reference = read(&ref_path, 1, 16384);
        for ms in samples::BEEPS_MS {
            let offset = lag(&pcm, &reference, ms as usize * 16 - 200, 400);
            eprintln!("{rate}Hz afconvert 偏移 {offset}");
            assert!(offset.abs() <= 1);
        }
    }
}

#[test]
fn export_wav() {
    export_and_read_back("cut.wav", Format::Wav16k);
}

#[test]
fn export_m4a() {
    export_and_read_back("cut.m4a", Format::M4a);
}

fn export_and_read_back(name: &str, format: Format) {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.wav");
    samples::wav(
        &source,
        RATE,
        1,
        &samples::beeps(RATE, 1, &samples::BEEPS_MS),
    )
    .unwrap();
    let path = dir.path().join(name);
    let cancel = Cancel::new();
    let mut pcm = decode::open(&source, 1, &cancel).unwrap();
    let exported =
        decode::export(&mut *pcm, 5 * 16000..10 * 16000, format, &path, &cancel).unwrap();
    assert_eq!(exported.frames, 80000);
    assert_eq!(exported.delay, 0);
    let pcm = read(&path, 1, 16384);
    assert_eq!(pcm.len(), 80000);
    assert_eq!(read(&path, 1, 1), pcm);
    assert_eq!(read(&path, 1, 7), pcm);
    assert_eq!(decode::info(&path, &cancel).unwrap().duration_ms, 5000);
    peak(&pcm, 16000, 80);
    peak(&pcm, 64000, 80);
    let ref_path = dir.path().join(format!("ref-{name}.wav"));
    assert!(
        Command::new("/usr/bin/afconvert")
            .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
            .arg(&path)
            .arg(&ref_path)
            .status()
            .unwrap()
            .success()
    );
    let reference = read(&ref_path, 1, 16384);
    assert_eq!(reference.len(), 80000);
    for center in [16000, 64000] {
        let offset = lag(&pcm, &reference, center - 200, 400);
        eprintln!("{name} afconvert 偏移 {offset}");
        assert!(offset.abs() <= 1);
    }
}

/// 采样率不是 16 kHz 的 AAC 要一路对得上。音画交错的视频更容易漂（见 `real_files.rs` 的 `sintel`）。
#[test]
fn resampled_aac_does_not_drift() {
    let dir = tempfile::tempdir().unwrap();
    for rate in [44_100u32, 48_000] {
        // 二十秒低频起伏的伪随机声，处处都能对得上位置。
        let (mut seed, mut low) = (1u32, 0f64);
        let noise: Vec<i16> = (0..rate * 20)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                low += (f64::from(seed >> 16) / 32768.0 - 1.0 - low) * 0.1;
                (low * 30_000.0) as i16
            })
            .collect();
        let wav = dir.path().join(format!("{rate}.wav"));
        let aac = dir.path().join(format!("{rate}.m4a"));
        samples::wav(&wav, rate, 1, &noise).unwrap();
        assert!(
            Command::new("/usr/bin/afconvert")
                .args(["-f", "m4af", "-d", "aac"])
                .arg(&wav)
                .arg(&aac)
                .status()
                .unwrap()
                .success()
        );
        let (a, b) = (read(&aac, 1, 16384), read(&wav, 1, 16384));
        assert_eq!(a.len(), 20 * RATE as usize);
        for second in [1, 10, 18] {
            let offset = lag(&a, &b, second * RATE as usize, 8000);
            assert!(offset.abs() <= 1, "{rate} Hz 第 {second} 秒偏 {offset} 帧");
        }
    }
}

#[test]
fn generated_dialogues() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/out");
    samples::generate(&out).unwrap();
    let cancel = Cancel::new();
    for lang in ["zh", "en"] {
        assert_eq!(
            decode::info(&out.join(format!("dialogue-{lang}.wav")), &cancel)
                .unwrap()
                .duration_ms,
            30000
        );
    }
    let aac = out.join("beeps.m4a");
    let pcm = read(&aac, 1, 16384);
    assert_eq!(pcm.len(), 12 * RATE as usize);
    for ms in samples::BEEPS_MS {
        peak(&pcm, ms as usize * 16, 80);
    }
    assert_eq!(read(&aac, 1, 1), pcm);
    assert_eq!(read(&aac, 1, 7), pcm);
}

#[test]
fn edited_mov_timeline() {
    let dir = tempfile::tempdir().unwrap();
    samples::two_tracks(dir.path()).unwrap();
    let cancel = Cancel::new();
    let path = dir.path().join("two-tracks.mov");
    let media = decode::info(&path, &cancel).unwrap();
    eprintln!("{media:?}");
    assert_eq!(media.tracks.len(), 2);
    assert_eq!(
        (media.tracks[0].start_ms, media.tracks[1].start_ms),
        (500, 1250)
    );
    assert_eq!(
        (media.tracks[0].duration_ms, media.tracks[1].duration_ms),
        (12000, 10000)
    );
    let pcm = decode::open(&path, 1, &cancel).unwrap();
    let origin = pcm.origin();
    assert_eq!(origin.ms(0), 500);
    eprintln!("first origin {origin:?}");
    let first = read(&path, 1, 16384);
    assert_eq!(first.len(), 12000 * 16);
    assert_eq!(read(&path, 1, 1), first);
    assert_eq!(read(&path, 1, 7), first);
    for ms in [1500, 3750, 8500, 11500] {
        peak(&first, origin.frame(ms) as usize, 32);
    }
    assert!(
        first[origin.frame(5000) as usize..origin.frame(6000) as usize]
            .iter()
            .all(|&s| s == 0)
    );
    let origin = decode::open(&path, 2, &cancel).unwrap().origin();
    assert_eq!(origin.ms(0), 1250);
    let second = read(&path, 2, 16384);
    for ms in [3250, 5250, 9250] {
        peak(&second, origin.frame(ms) as usize, 32);
    }
}

#[test]
fn bad_files_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = Cancel::new();
    let path = dir.path().join("bad.wav");
    for bytes in [b"".as_slice(), b"not audio".as_slice()] {
        std::fs::write(&path, bytes).unwrap();
        assert!(matches!(
            decode::info(&path, &cancel),
            Err(Error::NotAudio(_))
        ));
        assert!(matches!(
            decode::open(&path, 1, &cancel),
            Err(Error::NotAudio(_))
        ));
    }
    let m4a = dir.path().join("truncated.m4a");
    std::fs::write(&m4a, &include_bytes!("../samples/en-dialog.m4a")[..16]).unwrap();
    assert!(matches!(
        decode::open(&m4a, 1, &cancel),
        Err(Error::NotAudio(_))
    ));
    let mp3 = dir.path().join("truncated.mp3");
    std::fs::write(&mp3, [0xff, 0xfb, 0x90, 0x00, 0x00]).unwrap();
    assert!(matches!(
        decode::open(&mp3, 1, &cancel),
        Err(Error::NotAudio(_))
    ));
    samples::wav(&path, RATE, 1, &[123; 1000]).unwrap();
    assert!(matches!(
        decode::open(&path, 0, &cancel),
        Err(Error::BadArgs(_))
    ));
    assert!(matches!(
        decode::open(&path, 2, &cancel),
        Err(Error::NoAudioTrack(1))
    ));
    let mut pcm = decode::open(&path, 1, &cancel).unwrap();
    cancel.cancel();
    assert!(matches!(pcm.read(&mut [0; 10]), Err(Error::Cancelled)));
    assert!(matches!(
        decode::info(&path, &cancel),
        Err(Error::Cancelled)
    ));
}

#[test]
fn channels_and_truncated_wav() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multichannel.wav");
    let samples = [32767, -32768, 2000, 3000, 4000, 5000, -1000, -1000].repeat(4000);
    samples::wav(&path, RATE, 8, &samples).unwrap();
    let pcm = read(&path, 1, 7);
    let average = (samples[..8].iter().map(|&x| f64::from(x)).sum::<f64>() / 8.0).round();
    assert_eq!(pcm, vec![average as i16; 4000]);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    if let Ok(mut stream) = decode::open(&path, 1, &Cancel::new()) {
        let mut result = 0;
        let mut buf = [0; 256];
        loop {
            match stream.read(&mut buf) {
                Ok(0) | Err(Error::NotAudio(_)) => break,
                Ok(n) => {
                    result += n;
                    assert!(result < 4000);
                }
                Err(e) => panic!("{e}"),
            }
        }
    }
}

#[test]
fn file_and_duration_limits() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.wav");
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(engine_audio::limits::MAX_FILE_BYTES + 1).unwrap();
    assert!(matches!(
        decode::open(&path, 1, &Cancel::new()),
        Err(Error::TooLarge(_))
    ));
    drop(f);
    samples::wav(&path, RATE, 1, &[0; 1]).unwrap();
    let data_bytes = (12 * 3600 + 1) * RATE * 2;
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(4)).unwrap();
    f.write_all(&(data_bytes + 36).to_le_bytes()).unwrap();
    f.seek(SeekFrom::Start(40)).unwrap();
    f.write_all(&data_bytes.to_le_bytes()).unwrap();
    f.set_len(u64::from(data_bytes) + 44).unwrap();
    assert!(matches!(
        decode::info(&path, &Cancel::new()),
        Err(Error::TooLarge(_))
    ));
}
