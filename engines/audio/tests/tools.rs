#![cfg(feature = "samples")]

use engine_audio::{
    samples,
    store::Store,
    tools::{self, Audio},
};
use engine_core::{
    Cancel,
    call::{Files, LocalHost, ToolError},
    spend::Ledger,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[cfg(target_os = "macos")]
use engine_audio::{
    Error,
    backend::{Backend, Identity, Raw, Request, Utterance},
    job::FakeClock,
};
#[cfg(target_os = "macos")]
use std::{sync::Arc, time::Duration};
#[cfg(target_os = "macos")]
struct Mock {
    clock: Arc<FakeClock>,
    identity: Identity,
}
#[cfg(target_os = "macos")]
impl Backend for Mock {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn transcribe(&mut self, r: &Request<'_>) -> Result<Raw, Error> {
        self.clock.advance(Duration::from_secs(200));
        Ok(Raw {
            utterances: vec![Utterance {
                start_ms: 0,
                end_ms: 500,
                text: format!("第{}片 & < -->\n下一行。", r.index + 1),
                ..Default::default()
            }],
            ..Default::default()
        })
    }
}

fn fixture(dir: &Path) -> String {
    let file = dir.join("dialogue.vtt");
    fs::write(&file, include_bytes!("../src/samples/dialogue.vtt")).unwrap();
    file.to_string_lossy().into_owned()
}

#[test]
fn manifest_examples() {
    let dir = tempfile::tempdir().unwrap();
    samples::subtitles(dir.path()).unwrap();
    #[cfg(target_os = "macos")]
    for name in ["dialogue-zh.wav", "dialogue-en.wav"] {
        samples::wav(&dir.path().join(name), 16000, 1, &vec![0; 16000 * 30]).unwrap();
    }
    let kit = tools::toolkit_with(Audio {
        ledger: Ledger::At(dir.path().join("ledger")),
        #[cfg(target_os = "macos")]
        backend: Some(Arc::new(|| {
            Box::new(Mock {
                clock: Arc::new(FakeClock::default()),
                identity: engine_audio::backend::local_identity(),
            })
        })),
        ..Default::default()
    });
    assert_eq!(kit.manifest().len(), 6);
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
    for spec in kit.manifest() {
        // 云端的清单例子在 cloud_tools.rs 使用模拟服务单独跑。
        if spec.name == "audio_transcribe_cloud" {
            continue;
        }
        if !cfg!(target_os = "macos")
            && matches!(
                spec.name.as_str(),
                "audio_info" | "audio_prep" | "audio_transcribe"
            )
        {
            continue;
        }
        for example in &spec.examples {
            let mut args = example.args.clone();
            if let Some(file) = args["file"].as_str() {
                if file.ends_with(".mov") {
                    continue;
                }
                args["file"] = json!(dir.path().join(Path::new(file).file_name().unwrap()));
            }
            let result = kit.call(&spec.name, &args, &ctx);
            if let Some(kind) = &example.expect.error {
                assert_eq!(&result.unwrap_err().kind, kind);
            } else {
                let out = result.unwrap();
                if let Some(text) = &example.expect.contains {
                    assert!(out.text.contains(text));
                }
                if let Some(data) = &example.expect.data {
                    for (key, value) in data {
                        assert_eq!(&out.data[key], value);
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn prep_mov_example() {
    let dir = tempfile::tempdir().unwrap();
    samples::two_tracks(dir.path()).unwrap();
    let kit = tools::toolkit();
    let spec = kit
        .manifest()
        .iter()
        .find(|s| s.name == "audio_prep")
        .unwrap();
    let example = spec
        .examples
        .iter()
        .find(|e| e.args["file"].as_str().unwrap_or("").ends_with(".mov"))
        .unwrap();
    let mut args = example.args.clone();
    args["file"] = json!(dir.path().join("two-tracks.mov"));
    let output = kit
        .call(
            "audio_prep",
            &args,
            &LocalHost { yes: false }.ctx(&Cancel::new()),
        )
        .unwrap();
    for (key, value) in example.expect.data.as_ref().unwrap() {
        assert_eq!(&output.data[key], value);
    }
}

#[test]
fn subtitles_ranges_speakers_and_cross_segment_find() {
    let dir = tempfile::tempdir().unwrap();
    let file = fixture(dir.path());
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
    let read = |args: Value| tools::call("audio_read", &args, &ctx).unwrap();
    let found = tools::call(
        "audio_find",
        &json!({"file":file,"query":"项目讨论明天继续"}),
        &ctx,
    )
    .unwrap();
    assert_eq!(found.data["total"], 1);
    assert_eq!(found.data["hits"][0]["location"]["segments"], json!([2, 3]));
    assert_eq!(found.data["hits"][0]["source"], "text");
    let found = tools::call(
        "audio_find",
        &json!({"file":file,"query":"HELLO WORLD"}),
        &ctx,
    )
    .unwrap();
    assert_eq!(found.data["total"], 1);
    let output = read(json!({"file":file,"speaker":"S1","segments":"2-"}));
    assert_eq!(output.data["total"], 2);
    assert_eq!(output.data["segments"][1]["start_ms"], 7000);
    assert_eq!(output.data["segments"][1]["end_ms"], 7000);
    assert!(
        read(json!({"file":file,"speaker":"S9"}))
            .text
            .contains("S2")
    );
    assert_eq!(read(json!({"file":file,"segments":"99-"})).data["total"], 0);
    assert_eq!(
        tools::call(
            "audio_read",
            &json!({"file":file,"segments":"1","start":"0"}),
            &ctx
        )
        .unwrap_err()
        .kind,
        "bad_args"
    );
    let gbk = dir.path().join("gbk.srt");
    fs::write(&gbk, include_bytes!("../src/samples/dialogue-gbk.srt")).unwrap();
    assert!(read(json!({"file":gbk})).text.contains("项目讨论"));
}

#[test]
fn paging_and_changed_filter() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("large.vtt");
    let mut vtt = "WEBVTT\n\n".to_owned();
    for i in 0..12 {
        let s = if i % 2 == 0 { "S1" } else { "S2" };
        vtt.push_str(&format!(
            "00:00:00.000 --> 00:00:01.000\n<v {s}>{}</v>\n\n",
            "字".repeat(1900)
        ));
    }
    fs::write(&file, &vtt).unwrap();
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
    let mut resume = tools::call("audio_read", &json!({"file":file}), &ctx)
        .unwrap()
        .next
        .unwrap();
    resume["file"] = json!(file);
    fs::write(&file, vtt.replace('字', "词")).unwrap();
    let error = tools::call("audio_read", &resume, &ctx).unwrap_err();
    assert_eq!(error.kind, "stale_cursor");
    assert_eq!(error.message, "续取位置已失效。");
    fs::write(&file, vtt).unwrap();
    for speaker in [None, Some("S1")] {
        let mut args = json!({"file":file});
        if let Some(s) = speaker {
            args["speaker"] = json!(s);
        }
        let mut ns = vec![];
        let mut collected = vec![];
        loop {
            let page = tools::call("audio_read", &args, &ctx).unwrap();
            collected.extend(page.data["segments"].as_array().unwrap().iter().cloned());
            ns.extend(
                page.data["segments"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s["n"].as_u64().unwrap()),
            );
            let Some(next) = page.next else { break };
            args["after"] = next["after"].clone();
            let mut changed = args.clone();
            changed["speaker"] = json!("S2");
            assert_eq!(
                tools::call("audio_read", &changed, &ctx).unwrap_err().kind,
                "stale_cursor"
            );
        }
        assert_eq!(
            ns,
            (1..=12)
                .filter(|n| speaker.is_none() || n % 2 == 1)
                .collect::<Vec<_>>()
        );
        let mut whole = vec![];
        for n in ns {
            let result = tools::call(
                "audio_read",
                &json!({"file":file,"segments":n.to_string()}),
                &ctx,
            )
            .unwrap();
            whole.extend(result.data["segments"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(collected, whole);
    }
}

#[test]
fn files_permissions_and_bytes_only() {
    struct Bytes(bool);
    impl Files for Bytes {
        fn read(&self, _: &str) -> Result<Vec<u8>, ToolError> {
            if self.0 {
                Ok(include_bytes!("../src/samples/dialogue.vtt").to_vec())
            } else {
                Err(ToolError::of("file"))
            }
        }
    }
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let mut ctx = host.ctx(&cancel);
    ctx.files = &Bytes(true);
    assert!(
        tools::call("audio_read", &json!({"file":"no-extension"}), &ctx)
            .unwrap()
            .text
            .contains("HELLO WORLD")
    );
    ctx.files = &Bytes(false);
    assert_eq!(
        tools::call("audio_read", &json!({"file":"dialogue.vtt"}), &ctx)
            .unwrap_err()
            .kind,
        "file"
    );
}

#[test]
fn recorded_transcript_old_cursor_and_no_store() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("recording.wav");
    fs::write(&file, b"simulated recording").unwrap();
    let ledger = Ledger::At(dir.path().join("ledger"));
    let kit = tools::toolkit_with(Audio {
        ledger: ledger.clone(),
        ..Default::default()
    });
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
    let args = json!({"file":file});
    let err = kit.call("audio_read", &args, &ctx).unwrap_err();
    assert_eq!(err.kind, "no_transcript");
    assert!(err.hint.contains("audio_transcribe"));
    let store = Store::at(&ledger).unwrap();
    let segments = (1..=6)
        .map(|n| engine_audio::transcript::Segment {
            n,
            start_ms: u64::from(n) * 1000,
            end_ms: u64::from(n) * 1000 + 500,
            speaker: Some("S1".into()),
            text: format!("第{n}段{}", "字".repeat(2000)),
            seam: false,
            words: vec![],
        })
        .collect::<Vec<_>>();
    let old = samples::fake_transcript(&store, &file, segments.clone()).unwrap();
    let page = kit.call("audio_read", &args, &ctx).unwrap();
    let mut next = args.clone();
    next["after"] = page.next.unwrap()["after"].clone();
    let mut work = store.begin(&old.state.settings).unwrap();
    let plan = engine_audio::plan::Plan {
        version: engine_audio::plan::VERSION,
        vad: "fake".into(),
        params: engine_audio::plan::Params::DEFAULT,
        origin: engine_audio::time::Origin::ZERO,
        range: [0, 104000],
        pieces: vec![],
    };
    let draft = work
        .create(&plan, old.state.precision, old.state.source)
        .unwrap();
    let page = kit.call("audio_read", &next, &ctx).unwrap();
    assert_eq!(page.data["id"], old.transcript.id);
    drop(draft);
    drop(work);
    samples::fake_transcript(&store, &file, segments).unwrap();
    let page = kit.call("audio_read", &next, &ctx).unwrap();
    assert_eq!(page.data["id"], old.transcript.id);
    let found = kit
        .call("audio_find", &json!({"file":file,"query":"第1段"}), &ctx)
        .unwrap();
    assert_eq!(found.data["hits"][0]["source"], "asr");
    let off = tools::toolkit_with(Audio {
        ledger: Ledger::Off,
        ..Default::default()
    });
    assert_eq!(
        off.call("audio_read", &args, &ctx).unwrap_err().kind,
        "no_transcript"
    );
    store.forget(&old.state.settings.recording).unwrap();
    assert_eq!(
        kit.call("audio_read", &next, &ctx).unwrap_err().kind,
        "stale_cursor"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn wav_info_and_prep() {
    use engine_core::call::AttachmentContent;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.wav");
    samples::wav(&file, 16000, 1, &vec![1; 16000 * 2]).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let ledger = Ledger::At(dir.path().join("ledger"));
    let store = Store::at(&ledger).unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let segment = engine_audio::transcript::Segment {
        n: 1,
        start_ms: 0,
        end_ms: 2000,
        speaker: Some("S1".into()),
        text: "模拟".into(),
        seam: false,
        words: vec![],
    };
    let f = samples::fake_transcript(&store, &file, vec![segment]).unwrap();
    let o = kit.call("audio_info", &json!({"file":file}), &ctx).unwrap();
    assert_eq!(o.data["duration_ms"], 2000);
    assert_eq!(o.data["transcripts"][0]["id"], f.transcript.id);
    assert_eq!(o.data["transcripts"][0]["complete"], true);
    assert_eq!(o.data["transcripts"][0]["model"], "fake");
    assert_eq!(o.data["transcripts"][0]["speakers"], 1);
    assert!(!o.text.contains("模拟"));
    let o = tools::call(
        "audio_prep",
        &json!({"file":file,"start":"1","end":"2.5"}),
        &ctx,
    )
    .unwrap();
    assert_eq!(o.data["duration_ms"], 1000);
    assert_eq!(o.attachments[0].filename, "test-1000-2000.wav");
    let AttachmentContent::TempFile(output) = &o.attachments[0].content else {
        panic!("需要临时附件")
    };
    let actual = engine_audio::decode::info(output.path(), &cancel).unwrap();
    assert_eq!(actual.duration_ms, 1000);
    assert_eq!(
        tools::call("audio_prep", &json!({"file":file,"end":"3"}), &ctx)
            .unwrap_err()
            .kind,
        "bad_args"
    );
    let subtitle = fixture(dir.path());
    let err = tools::call("audio_info", &json!({"file":subtitle}), &ctx).unwrap_err();
    assert_eq!(err.kind, "not_audio");
    assert!(err.hint.contains("audio_read"));
}

#[test]
fn find_words_time_filter_and_disconnected_segments() {
    use engine_audio::transcript::{Segment, Word};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fake.wav");
    fs::write(&file, b"recording").unwrap();
    let ledger = Ledger::At(dir.path().join("store"));
    let store = Store::at(&ledger).unwrap();
    let segments = vec![
        Segment {
            n: 1,
            start_ms: 1000,
            end_ms: 2000,
            speaker: Some("S1".into()),
            text: "甲乙".into(),
            seam: false,
            words: vec![
                Word {
                    start_ms: 1100,
                    end_ms: Some(1200),
                    text: "甲".into(),
                },
                Word {
                    start_ms: 1500,
                    end_ms: Some(1600),
                    text: "乙".into(),
                },
            ],
        },
        Segment {
            n: 2,
            start_ms: 2000,
            end_ms: 3000,
            speaker: Some("S2".into()),
            text: "中间".into(),
            seam: false,
            words: vec![],
        },
        Segment {
            n: 3,
            start_ms: 3000,
            end_ms: 4000,
            speaker: Some("S1".into()),
            text: "丙丁".into(),
            seam: false,
            words: vec![],
        },
        Segment {
            n: 4,
            start_ms: 4000,
            end_ms: 5000,
            speaker: Some("S1".into()),
            text: "world hello".into(),
            seam: false,
            words: vec![],
        },
    ];
    samples::fake_transcript(&store, &file, segments).unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let found = kit
        .call("audio_find", &json!({"file":file,"query":"乙中间"}), &ctx)
        .unwrap();
    assert_eq!(found.data["total"], 1);
    assert_eq!(found.data["hits"][0]["location"]["start_ms"], 1500);
    assert_eq!(found.data["hits"][0]["location"]["end_ms"], 3000);
    let found = kit
        .call(
            "audio_find",
            &json!({"file":file,"query":"乙丙","speaker":"S1"}),
            &ctx,
        )
        .unwrap();
    assert_eq!(found.data["total"], 0);
    let found = kit
        .call(
            "audio_find",
            &json!({"file":file,"query":"hello world"}),
            &ctx,
        )
        .unwrap();
    assert_eq!(found.data["total"], 2);
    assert_eq!(found.data["hits"][0]["how"], "words");
    let found = kit
        .call(
            "audio_find",
            &json!({"file":file,"query":"甲乙","start":"2","end":"4"}),
            &ctx,
        )
        .unwrap();
    assert_eq!(found.data["total"], 0);
    let found = kit
        .call(
            "audio_find",
            &json!({"file":file,"query":"甲","max_hits":0}),
            &ctx,
        )
        .unwrap();
    assert_eq!(found.data["total"], 1);
    assert_eq!(found.data["hits"], json!([]));
}

#[test]
fn very_long_segment_and_oversized_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("large.vtt");
    fs::write(&file,format!("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\n{}\n\n00:00:01.000 --> 00:00:02.000\n下一段\n","字".repeat(9000))).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let output = tools::call("audio_read", &json!({"file":file}), &ctx).unwrap();
    assert_eq!(output.data["segments"].as_array().unwrap().len(), 1);
    // 一段超过一页：只给开头，说清还有多少、去哪看；data 里也不带全文
    let segment = &output.data["segments"][0];
    assert_eq!(segment["text"].as_str().unwrap().chars().count(), 8000);
    assert_eq!(segment["omitted_chars"], 1000);
    assert!(output.text.chars().count() < 8300);
    assert!(output.text.contains("还有 1000 字"));
    assert!(output.text.contains("txt_read") && output.text.contains("audio_find"));
    let mut args = json!({"file":file});
    args["after"] = output.next.unwrap()["after"].clone();
    let rest = tools::call("audio_read", &args, &ctx).unwrap();
    assert_eq!(rest.data["segments"][0]["text"], "下一段");
    assert!(rest.data["segments"][0].get("omitted_chars").is_none());
    assert!(rest.next.is_none());
    let file = dir.path().join("too-large.wav");
    fs::File::create(&file)
        .unwrap()
        .set_len(engine_audio::limits::MAX_FILE_BYTES + 1)
        .unwrap();
    let err = tools::call("audio_read", &json!({"file":file}), &ctx).unwrap_err();
    assert_eq!(err.kind, "too_large");
    // 文件太大靠缩小时间范围没用
    assert!(!err.hint.contains("start") && err.hint.contains("4 GB"));
}

#[cfg(target_os = "macos")]
#[test]
fn transcription_resume_and_reuse() {
    use engine_audio::{
        backend::local_identity,
        job::{Clock, FakeClock},
        plan::{Params, Piece, Plan},
        store::{self, Settings, Source, Track},
        time::Origin,
    };
    use std::{sync::Arc, time::Duration};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("speech.wav");
    samples::wav(&file, 16000, 1, &vec![0; 16000 * 3]).unwrap();
    let ledger = Ledger::At(dir.path().join("ledger"));
    let store = Store::at(&ledger).unwrap();
    let cancel = Cancel::new();
    let recording = store::fingerprint_file(&file, &cancel).unwrap();
    let identity = local_identity();
    let settings = Settings {
        recording: recording.clone(),
        route: identity.route.clone(),
        model: identity.model.clone(),
        region: None,
        language: None,
        track: 1,
        range: None,
        speakers: false,
        speaker_count: None,
    };
    store
        .save_track(
            &recording,
            1,
            Track {
                origin: Origin::ZERO,
                frames: 48000,
            },
        )
        .unwrap();
    let plan = Plan {
        version: engine_audio::plan::VERSION,
        vad: "test".into(),
        params: Params::DEFAULT,
        origin: Origin::ZERO,
        range: [0, 48000],
        pieces: (0..3)
            .map(|i| Piece {
                frames: [i * 16000, (i + 1) * 16000],
                cut: [None, None],
                speech: vec![[i * 16000, (i + 1) * 16000]],
            })
            .collect(),
    };
    let mut work = store.begin(&settings).unwrap();
    work.create(&plan, identity.precision, Source::read(&file).unwrap())
        .unwrap();
    let clock = Arc::new(FakeClock::default());
    let mock_clock = clock.clone();
    let audio = Audio {
        ledger: ledger.clone(),
        clock: Some(clock.clone()),
        backend: Some(Arc::new(move || {
            Box::new(Mock {
                clock: mock_clock.clone(),
                identity: local_identity(),
            })
        })),
        model_dir: Some(dir.path().join("missing")),
        ..Default::default()
    };
    let kit = tools::toolkit_with(audio);
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let args = json!({"file":file,"language":"auto","fresh":true});
    assert_eq!(
        kit.call("audio_transcribe", &args, &ctx).unwrap_err().kind,
        "busy"
    );
    drop(work);
    let partial = kit.call("audio_transcribe", &args, &ctx).unwrap();
    assert_eq!(partial.data["status"], "partial");
    assert_eq!(partial.data["done_ms"], 2000);
    assert!(partial.attachments.is_empty());
    assert_eq!(
        kit.call("audio_read", &json!({"file":file}), &ctx)
            .unwrap_err()
            .kind,
        "no_transcript"
    );
    let mut resume = args.clone();
    resume
        .as_object_mut()
        .unwrap()
        .extend(partial.next.unwrap().as_object().unwrap().clone());
    assert_eq!(resume["fresh"], false);
    let mut wrong = resume.clone();
    wrong["language"] = json!("en");
    assert_eq!(
        kit.call("audio_transcribe", &wrong, &ctx).unwrap_err().kind,
        "stale_cursor"
    );
    let done = kit.call("audio_transcribe", &resume, &ctx).unwrap();
    assert_eq!(done.data["status"], "done");
    assert_eq!(done.data["total"], 3);
    assert_eq!(done.data["segments"].as_array().unwrap().len(), 1);
    let f = store.current(&settings).unwrap().unwrap();
    let engine_core::call::AttachmentContent::Bytes(bytes) = &done.attachments[0].content else {
        panic!("VTT")
    };
    let parsed = engine_txt::subtitles(bytes, &Default::default()).unwrap();
    assert_eq!(parsed.cues.len(), 3);
    for (cue, seg) in parsed.cues.iter().zip(&f.transcript.segments) {
        assert_eq!((cue.start_ms, cue.end_ms), (seg.start_ms, seg.end_ms));
        assert_eq!(cue.voices[0].text, seg.text);
    }
    let missing = tools::toolkit_with(Audio {
        ledger,
        model_dir: Some(dir.path().join("missing")),
        ..Default::default()
    });
    assert_eq!(
        missing
            .call("audio_transcribe", &json!({"file":file}), &ctx)
            .unwrap()
            .data["cached"],
        true
    );
    #[cfg(feature = "local-sensevoice")]
    assert_eq!(
        missing
            .call("audio_transcribe", &args, &ctx)
            .unwrap_err()
            .kind,
        "no_local_model"
    );
    assert_eq!(
        kit.call("audio_read", &json!({"file":file}), &ctx)
            .unwrap()
            .data["total"],
        3
    );
    assert_eq!(
        kit.call("audio_find", &json!({"file":file,"query":"下一行"}), &ctx)
            .unwrap()
            .data["total"],
        3
    );
    assert_eq!(
        kit.call("audio_info", &json!({"file":file}), &ctx)
            .unwrap()
            .data["transcripts"][0]["complete"],
        true
    );
    assert_eq!(store.list().unwrap().len(), 1);
    assert!(clock.now() >= Duration::from_secs(600));
    let silent = kit.call("audio_transcribe", &args, &ctx).unwrap();
    assert_eq!(silent.data["total"], 0);
    assert_ne!(silent.data["id"], done.data["id"]);
    let engine_core::call::AttachmentContent::Bytes(bytes) = &silent.attachments[0].content else {
        panic!("VTT");
    };
    assert_eq!(bytes, b"WEBVTT\n\n");
    for (start, end) in [("0", "4"), ("3", "4"), ("2", "1"), ("0", "0")] {
        let err = kit
            .call(
                "audio_transcribe",
                &json!({"file":file,"start":start,"end":end}),
                &ctx,
            )
            .unwrap_err();
        assert_eq!(err.kind, "bad_args");
        assert!(err.message.contains("00:00 到 00:03"));
    }
    #[cfg(not(feature = "local-sensevoice"))]
    assert_eq!(
        missing
            .call("audio_transcribe", &args, &ctx)
            .unwrap_err()
            .kind,
        "unsupported"
    );

    // 调用方只有字节，不交出真实路径时也能转写。
    struct Bytes(Vec<u8>);
    impl Files for Bytes {
        fn read(&self, _: &str) -> Result<Vec<u8>, ToolError> {
            Ok(self.0.clone())
        }
    }
    let bytes = Bytes(fs::read(&file).unwrap());
    let mut bytes_ctx = LocalHost { yes: false }.ctx(&cancel);
    bytes_ctx.files = &bytes;
    let cached = kit
        .call(
            "audio_transcribe",
            &json!({"file":"recording.wav"}),
            &bytes_ctx,
        )
        .unwrap();
    assert_eq!(cached.data["cached"], true);
    assert_eq!(cached.data["id"], silent.data["id"]);

    let off = tools::toolkit_with(Audio {
        ledger: Ledger::Off,
        backend: Some(Arc::new(|| {
            Box::new(Mock {
                clock: Arc::new(FakeClock::default()),
                identity: local_identity(),
            })
        })),
        ..Default::default()
    });
    let result = off
        .call(
            "audio_transcribe",
            &json!({"file":"recording.wav"}),
            &bytes_ctx,
        )
        .unwrap();
    assert_eq!(result.data["status"], "done");
    assert!(result.next.is_none());
    assert_eq!(result.data["total"], 0);
}

#[test]
fn a_hit_across_two_people_names_neither() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("talk.vtt");
    fs::write(
        &file,
        "WEBVTT\n\n00:01.000 --> 00:02.000\n<v S2>我们明天</v>\n\n00:02.000 --> 00:03.000\n<v S1>再说吧</v>\n",
    )
    .unwrap();
    let kit = tools::toolkit();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for (query, speaker) in [("明天再说", json!(null)), ("明天", json!("S2"))] {
        let out = kit
            .call("audio_find", &json!({"file":file,"query":query}), &ctx)
            .unwrap();
        assert_eq!(out.data["total"], 1);
        assert_eq!(out.data["hits"][0]["location"]["speaker"], speaker);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_rest_of_a_long_transcript_reads_from_the_same_version() {
    use engine_audio::{
        backend::local_identity,
        plan::{Params, Piece, Plan},
        store::{self, Settings, Source, Track},
        time::Origin,
    };
    struct Long(Identity, char);
    impl Backend for Long {
        fn identity(&self) -> &Identity {
            &self.0
        }
        fn transcribe(&mut self, _: &Request<'_>) -> Result<Raw, Error> {
            Ok(Raw {
                utterances: (0..5)
                    .map(|i| Utterance {
                        start_ms: i * 100,
                        end_ms: i * 100 + 50,
                        text: format!("{i}{}", self.1.to_string().repeat(3000)),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("speech.wav");
    samples::wav(&file, 16000, 1, &vec![0; 16000 * 3]).unwrap();
    let ledger = Ledger::At(dir.path().join("ledger"));
    let store = Store::at(&ledger).unwrap();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let recording = store::fingerprint_file(&file, &cancel).unwrap();
    let bounds = Track {
        origin: Origin::ZERO,
        frames: 48000,
    };
    store.save_track(&recording, 1, bounds).unwrap();
    let identity = local_identity();
    // 先转一段，再转整条：不绑版本的话，接着读会读到整条那份
    for (range, letter) in [(Some([16000, 32000]), '甲'), (None, '乙')] {
        let settings = Settings {
            recording: recording.clone(),
            route: identity.route.clone(),
            model: identity.model.clone(),
            region: None,
            language: None,
            track: 1,
            range,
            speakers: false,
            speaker_count: None,
        };
        let frames = range.unwrap_or([0, 48000]);
        let plan = Plan {
            version: engine_audio::plan::VERSION,
            vad: "test".into(),
            params: Params::DEFAULT,
            origin: Origin::ZERO,
            range: frames,
            pieces: vec![Piece {
                frames,
                cut: [None, None],
                speech: vec![frames],
            }],
        };
        let mut work = store.begin(&settings).unwrap();
        work.create(&plan, identity.precision, Source::read(&file).unwrap())
            .unwrap();
        drop(work);
        let kit = tools::toolkit_with(Audio {
            ledger: ledger.clone(),
            backend: Some(Arc::new(move || Box::new(Long(local_identity(), letter)))),
            ..Default::default()
        });
        let mut args = json!({"file":file});
        if range.is_some() {
            args["start"] = json!("1");
            args["end"] = json!("2");
        }
        let done = kit.call("audio_transcribe", &args, &ctx).unwrap();
        assert_eq!(done.data["segments"].as_array().unwrap().len(), 2);
        assert_eq!(done.data["cached"], false);
    }
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let again = kit
        .call(
            "audio_transcribe",
            &json!({"file":file,"start":"1","end":"2"}),
            &ctx,
        )
        .unwrap();
    // 交回的键清单里都得声明
    let spec = kit
        .manifest()
        .iter()
        .find(|s| s.name == "audio_transcribe")
        .unwrap();
    let schema = &spec.result_schema;
    for key in again.data.as_object().unwrap().keys() {
        assert!(schema["properties"].get(key).is_some(), "{key}");
    }
    let after = again.data["read_after"].as_str().unwrap();
    assert!(again.text.contains(after));
    let rest = kit
        .call("audio_read", &json!({"file":file,"after":after}), &ctx)
        .unwrap();
    assert_eq!(rest.data["segments"][0]["n"], 3);
    assert!(
        rest.data["segments"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("2甲")
    );
}

#[test]
fn a_recording_hit_outside_the_asked_time_does_not_count() {
    use engine_audio::transcript::{Segment, Word};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fake.wav");
    fs::write(&file, b"recording").unwrap();
    let ledger = Ledger::At(dir.path().join("store"));
    let store = Store::at(&ledger).unwrap();
    let word = |start_ms: u64, text: &str| Word {
        start_ms,
        end_ms: Some(start_ms + 500),
        text: text.into(),
    };
    let segment = |n, start_ms, end_ms, words: Vec<Word>, text: &str| Segment {
        n,
        start_ms,
        end_ms,
        speaker: None,
        text: text.into(),
        seam: false,
        words,
    };
    samples::fake_transcript(
        &store,
        &file,
        vec![
            segment(
                1,
                1000,
                9000,
                vec![word(1000, "甲"), word(8000, "乙")],
                "甲乙",
            ),
            // 整句在 11 秒，两个词倒过来又在 18 秒出现一次
            segment(
                2,
                10000,
                13000,
                vec![word(11000, "hello "), word(11500, "world")],
                "hello world",
            ),
            segment(
                3,
                17000,
                20000,
                vec![word(18000, "world "), word(19000, "hello")],
                "world hello",
            ),
            // 没有逐字时间的照旧按段
            segment(4, 30000, 39000, vec![], "丙丁"),
            // 同一段里先有整句，后面倒过来又说一次
            segment(
                5,
                51000,
                59000,
                vec![
                    word(51000, "good "),
                    word(51500, "night "),
                    word(57000, "night "),
                    word(57500, "good"),
                ],
                "good night night good",
            ),
            // 时间里外各有几个，字没有结束时间
            segment(
                6,
                60000,
                69000,
                [
                    (60000, "red "),
                    (60500, "blue "),
                    (61000, "and "),
                    (61500, "red "),
                ]
                .map(|(start_ms, text)| Word {
                    end_ms: None,
                    ..word(start_ms, text)
                })
                .into(),
                "red blue and red ",
            ),
        ],
    )
    .unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let find = |args: Value| {
        let mut all = json!({"file":file});
        all.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        kit.call("audio_find", &all, &ctx).unwrap()
    };
    let out = find(json!({"query":"甲","start":"7","end":"9"}));
    assert_eq!(out.data["total"], 0);
    assert_eq!(out.data["hits"], json!([]));
    assert_eq!(out.data["truncated"], false);
    assert!(out.text.starts_with("找到 0 处"));
    assert_eq!(
        find(json!({"query":"乙","start":"7","end":"9"})).data["total"],
        1
    );
    assert_eq!(
        find(json!({"query":"甲","start":"0","end":"2"})).data["total"],
        1
    );
    assert_eq!(find(json!({"query":"甲","end":"1"})).data["total"], 0);
    let out = find(json!({"query":"hello world","start":"17"}));
    assert_eq!(out.data["total"], 2);
    assert_eq!(out.data["hits"][0]["how"], "words");
    assert_eq!(out.data["hits"][0]["location"]["start_ms"], 18000);
    let out = find(json!({"query":"hello","start":"11","max_hits":1}));
    assert_eq!(out.data["total"], 2);
    assert_eq!(out.data["hits"].as_array().unwrap().len(), 1);
    assert_eq!(out.data["truncated"], true);
    assert_eq!(find(json!({"query":"丙","start":"38"})).data["total"], 1);
    let out = find(json!({"query":"good night","start":"56","end":"59"}));
    assert_eq!(out.data["total"], 2, "{}", out.text);
    assert_eq!(out.data["hits"][0]["how"], "words");
    assert_eq!(out.data["hits"][0]["location"]["start_ms"], 57000);
    assert_eq!(out.data["hits"][1]["location"]["start_ms"], 57500);
    assert_eq!(
        find(json!({"query":"good night","end":"53","start":"50"})).data["hits"][0]["how"],
        "phrase"
    );
    let times = |out: engine_core::call::Output| -> Vec<Value> {
        let hits = out.data["hits"].as_array().unwrap().iter();
        hits.map(|h| json!([h["location"]["start_ms"], h["location"]["end_ms"]]))
            .collect()
    };
    let out = find(json!({"query":"blue red","start":"60.5","end":"62"}));
    assert_eq!(times(out), [json!([60500, 61000]), json!([61500, 69000])]);
    // 后面的字裁掉了，前面那个的结束不能跟着跑到段尾
    let out = find(json!({"query":"and blue","start":"60.5","end":"61.5"}));
    assert_eq!(times(out), [json!([60500, 61000]), json!([61000, 61500])]);
}

#[test]
fn a_damaged_subtitle_is_not_an_empty_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("broken.vtt");
    fs::write(&file, "WEBVTT\n\n00:00:XX.000 --> 00:00:02.000\n内容还在\n").unwrap();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for (tool, args) in [
        ("audio_read", json!({"file":file})),
        ("audio_find", json!({"file":file,"query":"内容"})),
    ] {
        let err = tools::call(tool, &args, &ctx).unwrap_err();
        assert_eq!(err.kind, "damaged");
        assert!(err.message.contains("读不懂"));
        assert!(err.hint.contains("-->"));
    }
    // 静音转出来的空稿照样能读
    fs::write(&file, "WEBVTT\n\n").unwrap();
    let out = tools::call("audio_read", &json!({"file":file}), &ctx).unwrap();
    assert_eq!(out.data["total"], 0);
}

#[test]
fn a_subtitle_has_no_second_track() {
    let dir = tempfile::tempdir().unwrap();
    let file = fixture(dir.path());
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let err = tools::call("audio_read", &json!({"file":file,"track":2}), &ctx).unwrap_err();
    assert_eq!(err.kind, "no_audio_track");
    // audio_info 不收字幕，不能叫人去调它
    assert!(err.message.contains("字幕"));
    assert!(err.hint.contains("track") && !err.hint.contains("audio_info"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_missing_track_of_a_recording_is_not_a_missing_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("one.wav");
    samples::wav(&file, 16000, 1, &vec![0; 16000]).unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger: Ledger::At(dir.path().join("ledger")),
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for (tool, mut args) in [
        ("audio_read", json!({"file":file})),
        ("audio_find", json!({"file":file,"query":"甲"})),
    ] {
        assert_eq!(
            kit.call(tool, &args, &ctx).unwrap_err().kind,
            "no_transcript"
        );
        args["track"] = json!(2);
        let err = kit.call(tool, &args, &ctx).unwrap_err();
        assert_eq!(err.kind, "no_audio_track");
        assert!(err.message.contains("一共 1 条"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn info_tells_the_settings_of_each_transcript_apart() {
    use engine_audio::{
        plan::{Params, Plan},
        store::{self, Settings, Source},
        time::Origin,
        transcript::Precision,
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("speech.wav");
    samples::wav(&file, 16000, 1, &vec![0; 16000]).unwrap();
    let ledger = Ledger::At(dir.path().join("ledger"));
    let store = Store::at(&ledger).unwrap();
    let cancel = Cancel::new();
    let recording = store::fingerprint_file(&file, &cancel).unwrap();
    let plain = Settings {
        recording,
        route: "local".into(),
        model: "fake".into(),
        region: None,
        language: None,
        track: 1,
        range: None,
        speakers: false,
        speaker_count: None,
    };
    let cloud = Settings {
        route: "bailian".into(),
        region: Some("singapore".into()),
        language: Some("en".into()),
        speakers: true,
        speaker_count: Some(3),
        ..plain.clone()
    };
    for settings in [plain, cloud] {
        let plan = Plan {
            version: engine_audio::plan::VERSION,
            vad: "test".into(),
            params: Params::DEFAULT,
            origin: Origin::ZERO,
            range: [0, 16000],
            pieces: vec![],
        };
        let mut work = store.begin(&settings).unwrap();
        work.create(&plan, Precision::Sentence, Source::read(&file).unwrap())
            .unwrap();
    }
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let out = kit.call("audio_info", &json!({"file":file}), &ctx).unwrap();
    let line = |route: &str| {
        out.text
            .lines()
            .find(|l| l.starts_with("稿件") && l.contains(route))
            .unwrap()
    };
    for part in ["语言 en", "提示 3 人", "地域 singapore"] {
        assert!(line("bailian").contains(part), "{}", line("bailian"));
    }
    for part in ["语言", "提示", "地域"] {
        assert!(!line("local").contains(part), "{}", line("local"));
    }
    let items = out.data["transcripts"].as_array().unwrap();
    let item = |route: &str| items.iter().find(|i| i["route"] == route).unwrap();
    assert_eq!(item("bailian")["language"], "en");
    assert_eq!(item("bailian")["speaker_count_hint"], 3);
    assert_eq!(item("bailian")["region"], "singapore");
    for key in ["language", "speaker_count_hint", "region"] {
        assert!(item("local").get(key).is_none());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_damaged_track_cache_repairs_itself() {
    use engine_audio::store::fingerprint_file;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("silence.wav");
    samples::wav(&file, 16000, 1, &vec![0; 16000]).unwrap();
    let ledger = Ledger::At(dir.path().join("ledger"));
    let kit = tools::toolkit_with(Audio {
        ledger: ledger.clone(),
        backend: Some(Arc::new(|| {
            Box::new(Mock {
                clock: Arc::new(FakeClock::default()),
                identity: engine_audio::backend::local_identity(),
            })
        })),
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let args = json!({"file": file});
    let call = |args: &Value| kit.call("audio_transcribe", args, &ctx);
    assert_eq!(call(&args).unwrap().data["duration_ms"], 1000);
    let store = Store::at(&ledger).unwrap();
    let recording = fingerprint_file(&file, &cancel).unwrap();
    let good = store.tracks(&recording).unwrap()[&1];
    let mut bad = good;
    bad.frames = 12000;
    store.save_track(&recording, 1, bad).unwrap();
    // 完成稿照它自己的范围写
    let cached = call(&args).unwrap();
    assert_eq!(cached.data["cached"], true);
    assert_eq!(cached.data["duration_ms"], 1000);
    assert!(cached.text.contains("00:01"), "{}", cached.text);
    let fresh = call(&json!({"file": file, "fresh": true})).unwrap();
    assert_eq!(fresh.data["duration_ms"], 1000);
    assert_eq!(store.tracks(&recording).unwrap()[&1], good);
}

#[cfg(target_os = "macos")]
#[test]
fn a_few_frames_export_whole() {
    let dir = tempfile::tempdir().unwrap();
    let kit = tools::toolkit();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for frames in [1, 7, 8] {
        let file = dir.path().join(format!("{frames}.wav"));
        samples::wav(&file, 16000, 1, &vec![100; frames]).unwrap();
        let out = kit
            .call(
                "audio_prep",
                &json!({"file": file, "format": "wav16k"}),
                &ctx,
            )
            .unwrap();
        let engine_core::call::AttachmentContent::TempFile(wav) = &out.attachments[0].content
        else {
            panic!("WAV")
        };
        let mut pcm = engine_audio::decode::open(wav.path(), 1, &cancel).unwrap();
        assert_eq!(pcm.skip(100, &cancel).unwrap(), frames as u64);
    }
}

#[test]
fn a_hit_across_overlapping_cues_covers_both() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("overlap.vtt");
    fs::write(
        &file,
        "WEBVTT\n\n00:00.000 --> 00:10.000\n甲\n\n00:01.000 --> 00:02.000\n乙\n",
    )
    .unwrap();
    let cancel = Cancel::new();
    let out = tools::call(
        "audio_find",
        &json!({"file": file, "query": "甲乙"}),
        &LocalHost { yes: false }.ctx(&cancel),
    )
    .unwrap();
    let hit = &out.data["hits"][0]["location"];
    assert_eq!(hit["segments"], json!([1, 2]));
    assert_eq!(
        (&hit["start_ms"], &hit["end_ms"]),
        (&json!(0), &json!(10000))
    );
}

#[test]
fn a_subtitle_missing_a_blank_line_keeps_both_cues() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tight.vtt");
    fs::write(
        &file,
        "WEBVTT\n\n00:01.000 --> 00:02.000\nhello\n00:02.000 --> 00:03.000\nworld\n",
    )
    .unwrap();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let out = tools::call("audio_read", &json!({"file":file}), &ctx).unwrap();
    assert_eq!(out.data["total"], 2);
    assert_eq!(out.data["segments"][0]["text"], "hello");
}

/// 和 engine-txt 按时间读字幕同一条规矩（`zero_length_cues_count_at_the_start`）。
#[test]
fn zero_length_cues_count_at_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("points.vtt");
    fs::write(
        &file,
        "WEBVTT\n\n00:01.500 --> 00:01.800\n河一\n\n00:05.000 --> 00:06.000\n河二\n\n\
         00:01.000 --> 00:01.000\n河三\n\n00:02.000 --> 00:02.000\n河四\n",
    )
    .unwrap();
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for (start, end, total) in [("1", "2", 2), ("2", "3", 1), ("0", "1", 0)] {
        let args = json!({"file":file,"start":start,"end":end});
        let read = tools::call("audio_read", &args, &ctx).unwrap();
        assert_eq!(read.data["total"], total, "{args}");
        let mut args = args;
        args["query"] = json!("河");
        let found = tools::call("audio_find", &args, &ctx).unwrap();
        assert_eq!(found.data["total"], total, "{args}");
    }
}

/// 按词退回时每段都有命中：只留要的几处，总数照旧数全。
#[test]
fn timed_word_hits_stop_at_the_limit_but_count_on() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("words.vtt");
    fs::write(
        &file,
        "WEBVTT\n\n00:01.000 --> 00:02.000\ncat and blue\n\n00:03.000 --> 00:04.000\nor cat, blue\n\n\
         00:09.000 --> 00:10.000\ncat, blue\n",
    )
    .unwrap();
    let cancel = Cancel::new();
    let out = tools::call(
        "audio_find",
        &json!({"file":file,"query":"blue cat","start":"0","end":"5","max_hits":1}),
        &LocalHost { yes: false }.ctx(&cancel),
    )
    .unwrap();
    assert_eq!(out.data["total"], 4);
    assert_eq!(out.data["truncated"], true);
    let hits = out.data["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["location"]["start_ms"], 1000);
}

#[test]
fn a_hit_needs_a_word_inside_the_asked_time() {
    use engine_audio::transcript::{Segment, Word};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fake.wav");
    fs::write(&file, b"recording").unwrap();
    let ledger = Ledger::At(dir.path().join("store"));
    let word = |start_ms, end_ms, text: &str| Word {
        start_ms,
        end_ms,
        text: text.into(),
    };
    let segment = |n, start_ms, end_ms, text: &str, words| Segment {
        n,
        start_ms,
        end_ms,
        speaker: None,
        seam: false,
        text: text.into(),
        words,
    };
    samples::fake_transcript(
        &Store::at(&ledger).unwrap(),
        &file,
        vec![
            segment(
                1,
                1000,
                2000,
                "甲乙",
                vec![word(1000, Some(1500), "甲"), word(1800, Some(2000), "乙")],
            ),
            // 没有逐字时间的照整段算
            segment(2, 5000, 6000, "丙丁", vec![]),
        ],
    )
    .unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger,
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    for (query, start, end, total) in [
        // 两个字中间的停顿
        ("甲乙", "1.55", "1.75", 0),
        ("甲乙", "1.4", "1.75", 1),
        ("甲乙", "1.55", "1.9", 1),
        ("甲乙", "1", "2", 1),
        ("丙丁", "5.5", "5.6", 1),
    ] {
        let args = json!({"file":file,"query":query,"start":start,"end":end});
        let out = kit.call("audio_find", &args, &ctx).unwrap();
        assert_eq!(out.data["total"], total, "{args}");
        assert_eq!(out.data["hits"].as_array().unwrap().len(), total);
    }
}

#[test]
#[cfg(target_os = "macos")]
fn an_end_rounded_past_the_track_finds_the_same_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("short.wav");
    samples::wav(&file, 16000, 1, &vec![0; 8500 * 16]).unwrap();
    let ledger = Ledger::At(dir.path().join("store"));
    let store = Store::at(&ledger).unwrap();
    samples::fake_transcript(
        &store,
        &file,
        vec![engine_audio::transcript::Segment {
            n: 1,
            start_ms: 8000,
            end_ms: 8500,
            text: "甲".into(),
            speaker: None,
            seam: false,
            words: vec![],
        }],
    )
    .unwrap();
    let kit = tools::toolkit_with(Audio {
        ledger,
        backend: Some(Arc::new(|| {
            Box::new(Mock {
                clock: Arc::new(FakeClock::default()),
                identity: Identity {
                    model: "fake".into(),
                    ..engine_audio::backend::local_identity()
                },
            })
        })),
        ..Default::default()
    });
    let cancel = Cancel::new();
    let ctx = LocalHost { yes: false }.ctx(&cancel);
    let args = json!({"file":file,"end":"9"});
    // 没记下音轨边界时，照盖住整条的那份稿的终点
    let read = kit.call("audio_read", &args, &ctx).unwrap();
    assert_eq!(read.data["total"], 1);
    let done = kit.call("audio_transcribe", &args, &ctx).unwrap();
    assert_eq!(done.data["cached"], true);
    assert_eq!(done.data["end_ms"], 8500);
    for range in [json!({"end":"9"}), json!({"start":"0","end":"9.4"})] {
        let mut args = range.clone();
        args["file"] = json!(file);
        let read = kit.call("audio_read", &args, &ctx).unwrap();
        assert_eq!(read.data["total"], 1, "{range}");
        args["query"] = json!("甲");
        let found = kit.call("audio_find", &args, &ctx).unwrap();
        assert_eq!(found.data["total"], 1, "{range}");
    }
    // 差了一秒以上就不是取整，三处都不认
    for (tool, kind) in [
        ("audio_transcribe", "bad_args"),
        ("audio_read", "no_transcript"),
        ("audio_find", "no_transcript"),
    ] {
        let mut args = json!({"file":file,"end":"9.5"});
        if tool == "audio_find" {
            args["query"] = json!("甲");
        }
        assert_eq!(kit.call(tool, &args, &ctx).unwrap_err().kind, kind);
    }
}
