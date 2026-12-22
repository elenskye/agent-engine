#![cfg(all(target_os = "macos", feature = "local-sensevoice"))]

use std::{path::Path, time::Instant};

use engine_audio::{
    Cancel, Error,
    backend::{Backend, Raw, Request},
    local::{self, SenseVoice},
    time::RATE,
};

#[path = "../src/sys/memory_probe.rs"]
mod memory_probe;

// 样本是已准备的 16 kHz 单声道 PCM16 WAV，按 RIFF 块读取，不能假定固定 44 字节头。
fn read_pcm(path: &Path) -> Vec<i16> {
    let wav = std::fs::read(path).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    let mut pos = 12;
    let mut format_ok = false;
    while pos + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let data = &wav[pos + 8..pos + 8 + size];
        match &wav[pos..pos + 4] {
            b"fmt " => {
                assert_eq!(u16::from_le_bytes(data[0..2].try_into().unwrap()), 1);
                assert_eq!(u16::from_le_bytes(data[2..4].try_into().unwrap()), 1);
                assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()), RATE);
                assert_eq!(u16::from_le_bytes(data[14..16].try_into().unwrap()), 16);
                format_ok = true;
            }
            b"data" => {
                assert!(format_ok);
                return data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b))
                    .collect();
            }
            _ => {}
        }
        pos += 8 + size + (size % 2);
    }
    panic!("样本缺少 PCM 数据");
}

fn transcribe(backend: &mut SenseVoice, pcm: &[i16], language: Option<&str>) -> Raw {
    backend
        .transcribe(&Request {
            index: 0,
            pcm,
            language,
            cancel: &Cancel::new(),
        })
        .unwrap()
}

#[test]
#[ignore = "需要本机 v2.0.4 动态库、模型和真实音频样本"]
fn real_model() {
    let dir = local::dir();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/audio/checks");
    let start = Instant::now();
    let mut backend = SenseVoice::new(&dir).unwrap();
    println!("安装检查（未载入模型） {:?}", start.elapsed());
    let mut first_piece = None;
    let mut first_elapsed = None;
    let mut probe_max_error = 0.0_f64;
    let references = std::fs::read_to_string(root.join("refs/probe-timing.tsv")).unwrap();
    for sample in ["zh-dialog", "en-dialog", "mix-dialog"] {
        let chunk_list = root.join("inputs/chunks").join(sample).join("chunks.tsv");
        let list = std::fs::read_to_string(chunk_list).unwrap();
        let mut word_times = Vec::new();
        let mut languages = Vec::new();
        for (i, line) in list.lines().enumerate() {
            let fields: Vec<_> = line.split('\t').collect();
            let offset: f64 = fields[1].parse().unwrap();
            let pcm = read_pcm(&root.join(fields[0]));
            assert!(pcm.len() <= 30 * RATE as usize);
            let before = Instant::now();
            let raw = transcribe(&mut backend, &pcm, None);
            let elapsed = before.elapsed();
            println!("{sample} 第 {i} 片，{elapsed:?} 语言 {:?}", raw.language);
            if first_piece.is_none() {
                first_elapsed = Some(elapsed);
                first_piece = Some(pcm.clone());
            }
            languages.push(raw.language.clone().unwrap());
            for u in raw.utterances {
                println!(
                    "[{:.3}–{:.3}] {}",
                    offset + u.start_ms as f64 / 1000.0,
                    offset + u.end_ms as f64 / 1000.0,
                    u.text
                );
                assert_eq!(
                    u.words.iter().map(|w| w.text.as_str()).collect::<String>(),
                    u.text
                );
                assert!(u.end_ms <= pcm.len() as u64 * 1000 / u64::from(RATE));
                word_times.extend(u.words.iter().map(|w| offset + w.start_ms as f64 / 1000.0));
            }
        }
        match sample {
            "zh-dialog" => assert_eq!(languages, ["zh"]),
            "en-dialog" => assert_eq!(languages, ["en"]),
            _ => assert_eq!(languages, ["zh", "en"]),
        }
        let mut previous_end = 0.0;
        for line in references.lines().skip(1) {
            let fields: Vec<_> = line.split('\t').collect();
            if fields[0] != sample {
                continue;
            }
            let expected: f64 = fields[2].parse().unwrap();
            let actual = word_times
                .iter()
                .copied()
                .find(|&t| t >= previous_end)
                .unwrap();
            let error = (actual - expected).abs();
            println!("{sample} 第 {} 段首字误差 {error:.3}s", fields[1]);
            assert!(error <= 0.3);
            probe_max_error = probe_max_error.max(error);
            previous_end = fields[3].parse().unwrap();
        }
    }
    let pcm = first_piece.unwrap();
    let before = Instant::now();
    transcribe(&mut backend, &pcm, None);
    let warm = before.elapsed();
    println!(
        "首片含载入 {:?}，同片热跑 {warm:?}，估计载入 {:?}；首字最大误差 {probe_max_error:.3}s",
        first_elapsed.unwrap(),
        first_elapsed.unwrap().saturating_sub(warm)
    );

    // 热身后连续转 60 片，比较驻留内存。允许分配器保留少量工作区。
    for _ in 0..5 {
        transcribe(&mut backend, &pcm, None);
    }
    let (baseline, _) = memory_probe::resident_bytes();
    let before = Instant::now();
    let mut max_resident = baseline;
    for _ in 0..60 {
        transcribe(&mut backend, &pcm, None);
        max_resident = max_resident.max(memory_probe::resident_bytes().0);
    }
    let (end, peak) = memory_probe::resident_bytes();
    const MIB: u64 = 1024 * 1024;
    println!(
        "连续 60 片平均 {:?}；驻留 {} → {} MiB，片后最大 {} MiB，进程峰值 {} MiB",
        before.elapsed() / 60,
        baseline / MIB,
        end / MIB,
        max_resident / MIB,
        peak / MIB
    );
    assert!(max_resident <= baseline + 32 * MIB);

    // 指定语言后重建，再还原自动识别；验证边界、取消和极短音频。
    assert_eq!(
        transcribe(&mut backend, &pcm, Some("zh"))
            .language
            .as_deref(),
        Some("zh")
    );
    assert_eq!(
        transcribe(&mut backend, &pcm, None).language.as_deref(),
        Some("zh")
    );
    let en_pcm = read_pcm(&root.join("inputs/chunks/en-dialog/0000000000.wav"));
    assert_eq!(
        transcribe(&mut backend, &en_pcm, Some("en"))
            .language
            .as_deref(),
        Some("en")
    );
    for count in [0, 1, RATE as usize / 10 - 1] {
        assert!(
            transcribe(&mut backend, &pcm[..count], None)
                .utterances
                .is_empty()
        );
    }
    let oversized = vec![0; 30 * RATE as usize + 1];
    let cancel = Cancel::new();
    let mut request = Request {
        index: 0,
        pcm: &oversized,
        language: None,
        cancel: &cancel,
    };
    assert!(matches!(
        backend.transcribe(&request),
        Err(Error::Internal(_))
    ));
    request.pcm = &pcm;
    cancel.cancel();
    assert_eq!(backend.transcribe(&request), Err(Error::Cancelled));
}

#[cfg(feature = "samples")]
fn tool_dialogue(lang: &str, expected: &[&str]) {
    use engine_audio::{
        samples,
        tools::{self, Audio},
    };
    use engine_core::{call::LocalHost, spend::Ledger};
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let sample_dir = std::env::var_os("ENGINE_AUDIO_SAMPLE_DIR").map(std::path::PathBuf::from);
    if sample_dir.is_none() {
        samples::dialogues(dir.path()).unwrap();
    }
    let file = sample_dir
        .as_deref()
        .unwrap_or(dir.path())
        .join(format!("dialogue-{lang}.wav"));
    let kit = tools::toolkit_with(Audio {
        ledger: Ledger::At(dir.path().join("ledger")),
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let out = kit
        .call(
            "audio_transcribe",
            &json!({"file":file,"language":lang}),
            &ctx,
        )
        .unwrap();
    println!("{}", out.text);
    assert_eq!(out.data["status"], "done");
    assert_eq!(out.data["duration_ms"], 30000);
    assert_eq!(out.data["precision"], "sentence");
    let engine_core::call::AttachmentContent::Bytes(vtt) = &out.attachments[0].content else {
        panic!("需要 VTT 附件");
    };
    let parsed = engine_txt::subtitles(vtt, &Default::default()).unwrap();
    assert_eq!(
        parsed.cues.len(),
        out.data["segments"].as_array().unwrap().len()
    );
    for (cue, segment) in parsed
        .cues
        .iter()
        .zip(out.data["segments"].as_array().unwrap())
    {
        assert_eq!(cue.voices[0].text, segment["text"].as_str().unwrap().trim());
        assert_eq!(cue.start_ms, segment["start_ms"].as_u64().unwrap());
        assert_eq!(cue.end_ms, segment["end_ms"].as_u64().unwrap());
    }
    let text = out.text.to_lowercase();
    for word in expected {
        assert!(text.contains(word), "缺少 {word}");
    }
    let segments = out.data["segments"].as_array().unwrap();
    assert!(segments.len() >= 3);
    assert!(segments[0]["start_ms"].as_u64().unwrap() <= 1000);
    assert!(segments.last().unwrap()["end_ms"].as_u64().unwrap() >= 20_000);
    assert!(segments.iter().all(|s| s.get("words").is_none()));
    assert!(segments.iter().all(|s| s["start_ms"].as_u64().unwrap()
        < s["end_ms"].as_u64().unwrap()
        && s["end_ms"].as_u64().unwrap() <= 30000));
    assert!(
        segments
            .windows(2)
            .all(|s| s[0]["start_ms"].as_u64() <= s[1]["start_ms"].as_u64())
    );
}

#[cfg(feature = "samples")]
#[test]
#[ignore = "需要本机模型和生成的对话 WAV"]
fn tool_dialogue_zh() {
    tool_dialogue("zh", &["引擎", "转写", "云端"]);
}

#[cfg(feature = "samples")]
#[test]
#[ignore = "需要本机模型和生成的对话 WAV"]
fn tool_dialogue_en() {
    tool_dialogue("en", &["audio engine", "transcription", "cloud"]);
}
