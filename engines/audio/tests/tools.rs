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
    let kit = tools::toolkit();
    assert_eq!(kit.manifest().len(), 4);
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
    for spec in kit.manifest() {
        if !cfg!(target_os = "macos") && matches!(spec.name.as_str(), "audio_info" | "audio_prep") {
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
    fs::write(&file, vtt).unwrap();
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let ctx = host.ctx(&cancel);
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
    let kit = tools::toolkit_with(Audio { ledger });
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
    let kit = tools::toolkit_with(Audio { ledger });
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
    assert!(output.next.is_some());
    let file = dir.path().join("too-large.wav");
    fs::File::create(&file)
        .unwrap()
        .set_len(engine_audio::limits::MAX_FILE_BYTES + 1)
        .unwrap();
    assert_eq!(
        tools::call("audio_read", &json!({"file":file}), &ctx)
            .unwrap_err()
            .kind,
        "too_large"
    );
}
