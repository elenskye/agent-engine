#![cfg(all(feature = "cloud", feature = "samples"))]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use engine_audio::{
    Cancel,
    backend::Request as PieceRequest,
    cloud::{
        Failure, Flash, Kind, LongFile, OpenAi, Pieces, Region, Reported, Task, TaskOptions,
        fake::{FakeCloud, Outcome, Route, ScriptLine},
        transport::{Body, Fault, Method, Request, SendError, Transport, UreqTransport},
    },
    decode::{self, Format},
    pcm::Memory,
    time::{Origin, RATE},
};
use engine_core::call::Zeroizing;
use serde_json::{Value, json};
use tempfile::tempdir;

fn test_key() -> Zeroizing<String> {
    Zeroizing::new("sk-test-key-do-not-leak-001".into())
}

fn short_pcm(seconds: usize) -> Vec<i16> {
    let n = seconds * RATE as usize;
    (0..n)
        .map(|i| ((i as f32 * 0.08).sin() * 6000.0) as i16)
        .collect()
}

fn reply_json(status: u16, value: Value, retry_after: Option<Duration>) -> Outcome {
    Outcome::Reply(status, value.to_string().into_bytes(), retry_after)
}

#[test]
fn openai_normal_parse_and_languages() {
    let body = json!({
        "languages": [{ "code": "en" }],
        "text": "Hello team, this is a short test.",
        "usage": { "seconds": 3, "type": "duration" }
    });
    let fake = Arc::new(FakeCloud::scripted([
        (Route::OpenAi, reply_json(200, body.clone(), None)),
        (Route::OpenAi, reply_json(200, body, None)),
    ]));
    let mut client = OpenAi::new(test_key(), fake.clone());
    let pcm = short_pcm(2);
    let cancel = Cancel::new();

    let answer = client
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: Some("en"),
                cancel: &cancel,
            },
            &|| Duration::from_secs(10),
        )
        .unwrap();

    assert_eq!(answer.used.seconds, Some(3.0));
    assert_eq!(answer.raw.language.as_deref(), Some("en"));
    assert!(answer.raw.usage.is_none());
    assert_eq!(answer.raw.utterances.len(), 1);
    let u = &answer.raw.utterances[0];
    assert_eq!((u.start_ms, u.end_ms), (0, 2000));
    assert_eq!(u.speaker, None);
    assert!(u.words.is_empty());
    assert_eq!(u.text, "Hello team, this is a short test.");

    // 不传 language 时不发送 languages[] 字段
    client
        .send(
            &PieceRequest {
                index: 1,
                pcm: &pcm,
                language: None,
                cancel: &cancel,
            },
            &|| Duration::from_secs(10),
        )
        .unwrap();

    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].has_key);
    let body0 = String::from_utf8_lossy(&reqs[0].body);
    assert!(body0.contains("name=\"languages[]\"\r\n\r\nen\r\n"));
    assert!(body0.contains("name=\"model\"\r\n\r\ngpt-transcribe\r\n"));
    let body1 = String::from_utf8_lossy(&reqs[1].body);
    assert!(!body1.contains("languages[]"));
}

#[test]
fn bailian_flash_normal_parse_and_delay_subtraction() {
    let body = json!({
        "output": {
            "request_id": "req-flash-1",
            "sentence": {
                "begin_time": 100,
                "channel_id": 0,
                "end_time": 1800,
                "sentence_end": true,
                "sentence_id": 1,
                "speaker_id": null,
                "text": "你好，世界。",
                "words": [
                    { "begin_time": 10, "end_time": 600, "fixed": true, "punctuation": "，", "speaker_id": null, "text": "你好" },
                    { "begin_time": 700, "end_time": 1800, "fixed": true, "punctuation": "。", "speaker_id": null, "text": "世界" }
                ]
            },
            "text": "你好，世界。"
        },
        "request_id": "req-flash-1",
        "usage": { "duration": 2 }
    });
    let fake = Arc::new(FakeCloud::scripted([(
        Route::Flash,
        reply_json(200, body, None),
    )]));
    let mut client = Flash::new(test_key(), Region::Beijing, fake.clone());
    let pcm = short_pcm(2);
    let cancel = Cancel::new();

    let answer = client
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: Some("zh"),
                cancel: &cancel,
            },
            &|| Duration::from_secs(10),
        )
        .unwrap();

    assert_eq!(answer.used.seconds, Some(2.0));
    assert!(answer.raw.usage.is_none());
    assert_eq!(answer.raw.utterances.len(), 1);
    let u = &answer.raw.utterances[0];
    assert_eq!(u.text, "你好，世界。");
    assert_eq!(u.speaker, None);
    assert_eq!(u.words.len(), 2);
    let joined: String = u.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(joined, u.text);
    // 第一个词 begin_time=10 扣掉编码延迟不会下溢
    assert!(u.words[0].start_ms <= 10);
    assert!(u.words[0].end_ms.is_some());
    assert!(u.end_ms <= 1800);

    let reqs = fake.requests();
    let payload: Value = serde_json::from_slice(&reqs[0].body).unwrap();
    assert_eq!(payload["parameters"]["format"], "m4a");
    assert_eq!(payload["parameters"]["language_hints"], json!(["zh"]));
    let data = payload["input"]["messages"][0]["content"][0]["input_audio"]["data"]
        .as_str()
        .unwrap();
    assert!(data.starts_with("data:audio/mp4;base64,"));
}

#[test]
fn bailian_longfile_full_flow_and_speakers() {
    let policy_resp = json!({
        "data": {
            "capacity_limit_mb": 999999,
            "expire_in_seconds": 300,
            "max_file_size_mb": 1024,
            "oss_access_key_id": "ak-demo",
            "policy": "policy-demo",
            "signature": "sig-demo",
            "upload_dir": "dashscope-instant/demo/dir",
            "upload_host": "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
            "x_oss_forbid_overwrite": "true",
            "x_oss_object_acl": "private"
        },
        "request_id": "req-p"
    });
    let submit_resp = json!({
        "output": {
            "task_id": "task_abc-123",
            "task_status": "PENDING"
        },
        "request_id": "req-s"
    });
    let poll_pending = json!({
        "output": { "task_id": "task_abc-123", "task_status": "PENDING" }
    });
    let poll_running = json!({
        "output": { "task_id": "task_abc-123", "task_status": "RUNNING" }
    });
    let poll_done = json!({
        "model": "qwen-audio-3.1-asr-flash-filetrans",
        "output": {
            "task_id": "task_abc-123",
            "task_status": "SUCCEEDED",
            "results": [{
                "subtask_status": "SUCCEEDED",
                "transcription_url": "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/prod/res-1.json?Signature=tok",
                "usage": { "duration": 12, "input_tokens": 0, "output_tokens": 0, "total_tokens": 0 }
            }]
        },
        "usage": { "duration": 12 }
    });
    let fetch_resp = json!({
        "properties": {
            "audio_format": "aac",
            "channels": [0],
            "original_duration_in_milliseconds": 15000,
            "original_sampling_rate": 16000
        },
        "transcripts": [{
            "channel_id": 0,
            "content_duration_in_milliseconds": 12000,
            "sentences": [
                {
                    "begin_time": 100,
                    "end_time": 3000,
                    "sentence_id": 1,
                    "speaker_id": 0,
                    "text": "甲说第一句。",
                    "words": [
                        { "begin_time": 100, "end_time": 1000, "punctuation": "", "text": "甲说" },
                        { "begin_time": 1000, "end_time": 3000, "punctuation": "。", "text": "第一句" }
                    ]
                },
                {
                    "begin_time": 3500,
                    "end_time": 7000,
                    "sentence_id": 2,
                    "speaker_id": 1,
                    "text": "乙回第二句。",
                    "words": [
                        { "begin_time": 3500, "end_time": 4500, "punctuation": "", "text": "乙回" },
                        { "begin_time": 4500, "end_time": 7000, "punctuation": "。", "text": "第二句" }
                    ]
                }
            ]
        }]
    });

    let fake = Arc::new(FakeCloud::scripted([
        (Route::Policy, reply_json(200, policy_resp, None)),
        (Route::Upload, Outcome::Reply(200, Vec::new(), None)),
        (Route::Submit, reply_json(200, submit_resp, None)),
        (Route::Poll, reply_json(200, poll_pending, None)),
        (Route::Poll, reply_json(200, poll_running, None)),
        (Route::Poll, reply_json(200, poll_done, None)),
        (Route::Fetch, reply_json(200, fetch_resp, None)),
    ]));

    let dir = tempdir().unwrap();
    let local_file = dir.path().join("private-meeting-name.m4a");
    fs::write(&local_file, b"fake-m4a-bytes").unwrap();

    let client = LongFile::new(test_key(), Region::Beijing, fake.clone());
    let cancel = Cancel::new();
    let oss = client
        .upload(&local_file, &|| Duration::from_secs(30), &cancel)
        .unwrap();
    assert_eq!(oss, "oss://dashscope-instant/demo/dir/audio-1.m4a");

    let task_id = client
        .submit(
            &oss,
            &TaskOptions {
                language: Some("zh"),
                speaker_count: Some(2),
            },
            Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(task_id, "task_abc-123");

    assert_eq!(
        client
            .poll(&task_id, Duration::from_secs(10), &cancel)
            .unwrap(),
        Task::Waiting { running: false }
    );
    assert_eq!(
        client
            .poll(&task_id, Duration::from_secs(10), &cancel)
            .unwrap(),
        Task::Waiting { running: true }
    );
    let url = match client
        .poll(&task_id, Duration::from_secs(10), &cancel)
        .unwrap()
    {
        Task::Done { url, used } => {
            assert_eq!(used.seconds, Some(12.0));
            url
        }
        other => panic!("expected Done, got {other:?}"),
    };

    let (raw, _) = client
        .fetch(&url, 150, Duration::from_secs(10), &cancel)
        .unwrap()
        .unwrap();
    assert!(raw.usage.is_none());
    assert_eq!(raw.utterances.len(), 2);
    assert_eq!(raw.utterances[0].speaker, Some(0));
    assert_eq!(raw.utterances[0].start_ms, 0); // 100 - 150 扣到 0
    assert_eq!(raw.utterances[0].end_ms, 2850);
    assert_eq!(raw.utterances[1].speaker, Some(1));
    assert_eq!(raw.utterances[1].start_ms, 3350);
    assert_eq!(raw.utterances[1].end_ms, 6850);

    // 确认上传与取结果都不带 Key，且不带本地文件名
    let reqs = fake.requests();
    let upload_req = reqs.iter().find(|r| r.route == Route::Upload).unwrap();
    assert!(!upload_req.has_key);
    assert!(!String::from_utf8_lossy(&upload_req.body).contains("private-meeting-name"));
    let fetch_req = reqs.iter().find(|r| r.route == Route::Fetch).unwrap();
    assert!(!fetch_req.has_key);
    let submit_req = reqs.iter().find(|r| r.route == Route::Submit).unwrap();
    let submit_json: Value = serde_json::from_slice(&submit_req.body).unwrap();
    assert_eq!(submit_json["parameters"]["diarization_enabled"], true);
    assert_eq!(submit_json["parameters"]["speaker_count"], 2);
    assert_eq!(submit_json["parameters"]["language_hints"], json!(["zh"]));
}

#[test]
fn english_word_spacing_and_mismatch_fallback() {
    let fetch_resp = json!({
        "transcripts": [{
            "channel_id": 0,
            "sentences": [
                {
                    "begin_time": 0,
                    "end_time": 4000,
                    "speaker_id": 0,
                    "text": "Hello, world! 2026 plan.",
                    "words": [
                        { "begin_time": 0, "end_time": 900, "text": "Hello", "punctuation": "," },
                        { "begin_time": 900, "end_time": 1800, "text": "world", "punctuation": "!" },
                        { "begin_time": 2000, "end_time": 2900, "text": "2026", "punctuation": "" },
                        { "begin_time": 3000, "end_time": 4000, "text": "plan", "punctuation": "." }
                    ]
                },
                {
                    "begin_time": 4100,
                    "end_time": 6000,
                    "speaker_id": 1,
                    "text": "测试API完成。",
                    "words": [
                        { "begin_time": 4100, "end_time": 4600, "text": "测试", "punctuation": "" },
                        { "begin_time": 4600, "end_time": 5100, "text": "API", "punctuation": "" },
                        { "begin_time": 5100, "end_time": 6000, "text": "完成", "punctuation": "。" }
                    ]
                },
                {
                    "begin_time": 6100,
                    "end_time": 8000,
                    "speaker_id": 0,
                    "text": "Sentence text does not match words.",
                    "words": [
                        { "begin_time": 6100, "end_time": 7000, "text": "other", "punctuation": "" },
                        { "begin_time": 7000, "end_time": 8000, "text": "tokens", "punctuation": "." }
                    ]
                }
            ]
        }]
    });
    let poll_done = json!({
        "output": {
            "task_status": "SUCCEEDED",
            "results": [{
                "subtask_status": "SUCCEEDED",
                "transcription_url": "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/r.json?s=1"
            }]
        }
    });
    let fake = Arc::new(FakeCloud::scripted([
        (Route::Poll, reply_json(200, poll_done, None)),
        (Route::Fetch, reply_json(200, fetch_resp, None)),
    ]));
    let client = LongFile::new(test_key(), Region::Beijing, fake);
    let cancel = Cancel::new();
    let Task::Done { url, .. } = client
        .poll("t-space", Duration::from_secs(5), &cancel)
        .unwrap()
    else {
        panic!("expected Done");
    };
    let (raw, _) = client
        .fetch(&url, 0, Duration::from_secs(5), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(raw.utterances.len(), 3);

    // 英文词间按原句补空格，空格跟在前一个词后面
    let en_words: Vec<&str> = raw.utterances[0]
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(en_words, vec!["Hello, ", "world! ", "2026 ", "plan."]);
    assert_eq!(en_words.concat(), raw.utterances[0].text);

    // 中英混排无空格不乱补
    let mixed_words: Vec<&str> = raw.utterances[1]
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(mixed_words, vec!["测试", "API", "完成。"]);
    assert_eq!(mixed_words.concat(), raw.utterances[1].text);

    // 对不上时以 text 为准、words 留空
    assert_eq!(
        raw.utterances[2].text,
        "Sentence text does not match words."
    );
    assert!(raw.utterances[2].words.is_empty());
}

#[test]
fn empty_speech_and_poll_edge_statuses() {
    // OpenAI 空文字
    let fake_oa = Arc::new(FakeCloud::scripted([(
        Route::OpenAi,
        reply_json(
            200,
            json!({ "text": "  ", "usage": { "seconds": 1 } }),
            None,
        ),
    )]));
    let mut oa = OpenAi::new(test_key(), fake_oa);
    let pcm = short_pcm(1);
    let cancel = Cancel::new();
    let ans = oa
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: None,
                cancel: &cancel,
            },
            &|| Duration::from_secs(5),
        )
        .unwrap();
    assert!(ans.raw.utterances.is_empty());

    // Flash 空文字（两种形状）
    let fake_fl = Arc::new(FakeCloud::scripted([
        (
            Route::Flash,
            reply_json(
                200,
                json!({
                    "output": {
                        "sentence": { "begin_time": 0, "end_time": 0, "text": "", "words": [] },
                        "text": ""
                    },
                    "usage": { "duration": 1 }
                }),
                None,
            ),
        ),
        (
            Route::Flash,
            reply_json(
                200,
                json!({ "output": { "sentence": null, "text": "" }, "usage": { "duration": 0 } }),
                None,
            ),
        ),
    ]));
    let mut fl = Flash::new(test_key(), Region::Beijing, fake_fl);
    for idx in 0..2 {
        let ans = fl
            .send(
                &PieceRequest {
                    index: idx,
                    pcm: &pcm,
                    language: None,
                    cancel: &cancel,
                },
                &|| Duration::from_secs(5),
            )
            .unwrap();
        assert!(ans.raw.utterances.is_empty());
    }

    // LongFile poll 各种状态与 fetch 链接失效
    let fake_lf = Arc::new(FakeCloud::scripted([
        (
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "SUCCEEDED",
                        "results": [{
                            "subtask_status": "FAILED",
                            "code": "SUCCESS_WITH_NO_VALID_FRAGMENT"
                        }]
                    },
                    "usage": { "duration": 0 }
                }),
                None,
            ),
        ),
        (
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "FAILED",
                        "results": [{
                            "subtask_status": "FAILED",
                            "code": "21050003_SUCCESS_WITH_NO_VALID_FRAGMENT"
                        }]
                    }
                }),
                None,
            ),
        ),
        (
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "FAILED",
                        "results": [{ "subtask_status": "FAILED", "code": "DECODE_FAIL" }]
                    }
                }),
                None,
            ),
        ),
        (
            Route::Poll,
            reply_json(
                200,
                json!({ "output": { "task_status": "CANCELED" } }),
                None,
            ),
        ),
        (
            Route::Poll,
            reply_json(200, json!({ "output": { "task_status": "UNKNOWN" } }), None),
        ),
        (
            Route::Poll,
            reply_json(404, json!({ "code": "TaskNotFound" }), None),
        ),
        (
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "SUCCEEDED",
                        "results": [{
                            "subtask_status": "SUCCEEDED",
                            "transcription_url": "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/expired.json?s=1"
                        }]
                    }
                }),
                None,
            ),
        ),
        (Route::Fetch, Outcome::Reply(403, b"Expired".to_vec(), None)),
        (
            Route::Fetch,
            Outcome::Reply(404, b"NotFound".to_vec(), None),
        ),
    ]));
    let lf = LongFile::new(test_key(), Region::Beijing, fake_lf);
    assert_eq!(
        lf.poll("t-1", Duration::from_secs(5), &cancel).unwrap(),
        Task::Silent {
            used: Reported {
                seconds: Some(0.0),
                tokens: None
            }
        }
    );
    assert_eq!(
        lf.poll("t-2", Duration::from_secs(5), &cancel).unwrap(),
        Task::Silent {
            used: Reported::default()
        }
    );
    assert_eq!(
        lf.poll("t-3", Duration::from_secs(5), &cancel).unwrap(),
        Task::Failed {
            code: "DECODE_FAIL".into()
        }
    );
    assert_eq!(
        lf.poll("t-4", Duration::from_secs(5), &cancel).unwrap(),
        Task::Failed {
            code: "CANCELED".into()
        }
    );
    assert_eq!(
        lf.poll("t-5", Duration::from_secs(5), &cancel).unwrap(),
        Task::Missing
    );
    assert_eq!(
        lf.poll("t-6", Duration::from_secs(5), &cancel).unwrap(),
        Task::Missing
    );
    let Task::Done { url, .. } = lf.poll("t-7", Duration::from_secs(5), &cancel).unwrap() else {
        panic!("expected Done");
    };
    for _ in 0..2 {
        // 链接失效
        let raw = lf.fetch(&url, 0, Duration::from_secs(5), &cancel).unwrap();
        assert!(raw.is_none());
    }
}

#[test]
fn bad_timestamps_keep_the_text_and_invalid_task_ids_are_rejected() {
    let bad_sentences = [
        // 负时间
        json!({ "begin_time": -1, "end_time": 100, "text": "a" }),
        // 非整数时间
        json!({ "begin_time": 1.5, "end_time": 100, "text": "a" }),
        // 结束早于开始
        json!({ "begin_time": 200, "end_time": 100, "text": "a" }),
        // 字符串时间
        json!({ "begin_time": "10", "end_time": 100, "text": "a" }),
        // 词的结束早于开始
        json!({
            "begin_time": 0, "end_time": 500, "text": "ab",
            "words": [{ "begin_time": 300, "end_time": 200, "text": "ab", "punctuation": "" }]
        }),
    ];
    let poll_done = json!({
        "output": {
            "task_status": "SUCCEEDED",
            "results": [{
                "subtask_status": "SUCCEEDED",
                "transcription_url": "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/bad.json?s=1"
            }]
        }
    });
    let mut steps = vec![(Route::Poll, reply_json(200, poll_done, None))];
    for sent in &bad_sentences {
        steps.push((
            Route::Fetch,
            reply_json(
                200,
                json!({ "transcripts": [{ "sentences": [sent] }] }),
                None,
            ),
        ));
    }
    let fake = Arc::new(FakeCloud::scripted(steps));
    let lf = LongFile::new(test_key(), Region::Beijing, fake.clone());
    let cancel = Cancel::new();
    let Task::Done { url, .. } = lf.poll("t-bad", Duration::from_secs(5), &cancel).unwrap() else {
        panic!("expected Done");
    };
    for _ in &bad_sentences {
        let raw = lf.fetch(&url, 0, Duration::from_secs(5), &cancel).unwrap();
        let utterances = raw.unwrap().0.utterances;
        assert_eq!(utterances.len(), 1);
        assert!(utterances[0].text.starts_with('a') && utterances[0].words.is_empty());
        assert!(utterances[0].start_ms <= utterances[0].end_ms);
    }

    // 非法 task_id：本地拒绝，不发请求
    let before = fake.count(Route::Poll);
    for bad_id in ["", "../etc", "a/b", "has space", &"a".repeat(129)] {
        let err = lf
            .poll(bad_id, Duration::from_secs(5), &cancel)
            .unwrap_err();
        assert_eq!(err.kind, Kind::Service);
    }
    assert_eq!(fake.count(Route::Poll), before);
}

#[test]
fn classification_table_every_row() {
    let pcm = short_pcm(1);
    let cancel = Cancel::new();

    // OpenAI 归类表逐行
    type Check = fn(&Failure);
    let openai_cases: Vec<(Outcome, Check)> = vec![
        (Outcome::NotSent(Fault::Network), |f| {
            assert!(
                matches!(f, Failure::NotAccepted { error, again: true, .. } if error.kind == Kind::Network)
            );
        }),
        (Outcome::NotSent(Fault::Timeout), |f| {
            assert!(
                matches!(f, Failure::NotAccepted { error, again: true, .. } if error.kind == Kind::Timeout)
            );
        }),
        (Outcome::Unknown(Fault::Network), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Network));
        }),
        (Outcome::Unknown(Fault::Timeout), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Timeout));
        }),
        (
            reply_json(
                429,
                json!({ "error": { "code": "rate_limit_exceeded" } }),
                Some(Duration::from_secs(7)),
            ),
            |f| {
                assert!(matches!(
                    f,
                    Failure::NotAccepted { error, retry_after: Some(d), again: true, .. }
                    if error.kind == Kind::RateLimited && *d == Duration::from_secs(7)
                ));
            },
        ),
        (
            reply_json(
                429,
                json!({ "error": { "code": "insufficient_quota" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota)
                );
            },
        ),
        (
            reply_json(
                429,
                json!({ "error": { "code": "credit_balance_exhausted" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota)
                );
            },
        ),
        (
            reply_json(
                429,
                json!({ "error": { "code": "billing_hard_limit_reached" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota)
                );
            },
        ),
        (
            reply_json(401, json!({ "error": { "code": "invalid_api_key" } }), None),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Auth)
                );
            },
        ),
        (
            reply_json(
                403,
                json!({ "error": { "code": "insufficient_quota" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota)
                );
            },
        ),
        (
            reply_json(
                400,
                json!({ "error": { "param": "file", "message": "Invalid file format" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::BadAudio)
                );
            },
        ),
        (
            reply_json(
                400,
                json!({ "error": { "code": "invalid_request_error" } }),
                None,
            ),
            |f| {
                assert!(
                    matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Service)
                );
            },
        ),
        (Outcome::Reply(413, Vec::new(), None), |f| {
            assert!(
                matches!(f, Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::TooLarge)
            );
        }),
        (Outcome::Reply(408, Vec::new(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Timeout));
        }),
        (Outcome::Reply(499, Vec::new(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Timeout));
        }),
        (Outcome::Reply(500, Vec::new(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Service));
        }),
        (Outcome::Reply(503, Vec::new(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Service));
        }),
        (
            reply_json(
                503,
                json!({ "error": { "code": "slow_down" } }),
                Some(Duration::from_secs(2)),
            ),
            |f| {
                assert!(matches!(
                    f,
                    Failure::NotAccepted { error, retry_after: Some(d), again: true, .. }
                    if error.kind == Kind::RateLimited && *d == Duration::from_secs(2)
                ));
            },
        ),
        (
            reply_json(
                503,
                json!({ "error": { "code": "server_overloaded" } }),
                None,
            ),
            |f| {
                assert!(matches!(f, Failure::NotAccepted { again: true, .. }));
            },
        ),
        (
            reply_json(
                503,
                json!({ "error": { "code": "engine_overloaded" } }),
                None,
            ),
            |f| {
                assert!(matches!(f, Failure::NotAccepted { again: true, .. }));
            },
        ),
        (Outcome::Reply(302, Vec::new(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Service));
        }),
        (Outcome::Reply(200, b"{not-json".to_vec(), None), |f| {
            assert!(matches!(f, Failure::Unknown(e) if e.kind == Kind::Service));
        }),
    ];

    let (outcomes, checks): (Vec<_>, Vec<_>) = openai_cases.into_iter().unzip();
    let fake_oa = Arc::new(FakeCloud::scripted(
        outcomes.into_iter().map(|o| (Route::OpenAi, o)),
    ));
    let mut oa = OpenAi::new(test_key(), fake_oa);
    for (idx, check) in checks.into_iter().enumerate() {
        let err = oa
            .send(
                &PieceRequest {
                    index: idx,
                    pcm: &pcm,
                    language: None,
                    cancel: &cancel,
                },
                &|| Duration::from_secs(5),
            )
            .unwrap_err();
        check(&err);
    }

    // 百炼特有的错误码归类（含 Throttling.AllocationQuota 可恢复 vs FreeTierOnly / Arrearage 额度）
    let fake_bl = Arc::new(FakeCloud::scripted([
        (
            Route::Flash,
            reply_json(
                429,
                json!({ "code": "Throttling.AllocationQuota" }),
                Some(Duration::from_secs(3)),
            ),
        ),
        (
            Route::Flash,
            reply_json(429, json!({ "code": "AllocationQuota.FreeTierOnly" }), None),
        ),
        (
            Route::Flash,
            reply_json(403, json!({ "code": "Arrearage" }), None),
        ),
        (
            Route::Flash,
            reply_json(401, json!({ "code": "InvalidApiKey" }), None),
        ),
        (
            Route::Flash,
            reply_json(400, json!({ "code": "AudioDecodeError" }), None),
        ),
        (
            Route::Flash,
            reply_json(503, json!({ "code": "ServiceUnavailable" }), None),
        ),
    ]));
    let mut fl = Flash::new(test_key(), Region::Singapore, fake_bl);
    let r = |fl: &mut Flash, i| {
        fl.send(
            &PieceRequest {
                index: i,
                pcm: &pcm,
                language: None,
                cancel: &cancel,
            },
            &|| Duration::from_secs(5),
        )
        .unwrap_err()
    };
    assert!(matches!(
        r(&mut fl, 0),
        Failure::NotAccepted { error, retry_after: Some(d), again: true, .. }
        if error.kind == Kind::RateLimited && d == Duration::from_secs(3)
    ));
    assert!(matches!(
        r(&mut fl, 1),
        Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota
    ));
    assert!(matches!(
        r(&mut fl, 2),
        Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota
    ));
    assert!(matches!(
        r(&mut fl, 3),
        Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Auth
    ));
    assert!(matches!(
        r(&mut fl, 4),
        Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::BadAudio
    ));
    assert!(matches!(
        r(&mut fl, 5),
        Failure::Unknown(e) if e.kind == Kind::Service
    ));
}

#[test]
fn error_codes_never_show_secrets() {
    let pcm = short_pcm(1);
    let cancel = Cancel::new();
    // 第二把 Key 只有字母和连字符，单看样子认不出。
    for key in ["sk-test-key-do-not-leak-001", "secret-key-letters-only"] {
        let long = format!("prefix-{key}");
        for (status, code, shown) in [
            (401, "invalid_api_key", true),
            (401, key, false),
            (400, long.as_str(), false),
            (401, "a1b2c3d4e5f6", false),
            (400, "https://example.com/x", false),
        ] {
            let body = json!({"error":{"code":code},"code":code});
            let fake = Arc::new(FakeCloud::scripted([
                (Route::OpenAi, reply_json(status, body.clone(), None)),
                (Route::Flash, reply_json(status, body.clone(), None)),
                (
                    Route::Poll,
                    reply_json(
                        200,
                        json!({"output":{"task_status":"FAILED","code":code}}),
                        None,
                    ),
                ),
            ]));
            let secret = Zeroizing::new(key.to_owned());
            let request = PieceRequest {
                index: 0,
                pcm: &pcm,
                language: None,
                cancel: &cancel,
            };
            let timeout = || Duration::from_secs(100);
            let mut texts = vec![];
            for failure in [
                OpenAi::new(secret.clone(), fake.clone())
                    .send(&request, &timeout)
                    .unwrap_err(),
                Flash::new(secret.clone(), Region::Beijing, fake.clone())
                    .send(&request, &timeout)
                    .unwrap_err(),
            ] {
                let Failure::NotAccepted { error, .. } = failure else {
                    panic!("{failure:?}")
                };
                texts.push(error.to_string());
            }
            let task = LongFile::new(secret, Region::Beijing, fake)
                .poll("task", timeout(), &cancel)
                .unwrap();
            let Task::Failed { code: failed } = task else {
                panic!("{task:?}")
            };
            texts.push(failed);
            for text in texts {
                assert_eq!(text.contains(code), shown, "{text}");
                assert!(!text.contains(key));
            }
        }
    }
}

#[test]
fn spend_limits_are_quota_not_throttling() {
    let pcm = short_pcm(1);
    let cancel = Cancel::new();
    for code in [
        "organization_spend_limit_exceeded",
        "project_spend_limit_exceeded",
        "api_key_spend_limit_exceeded",
        "organization_usage_limit_exceeded",
    ] {
        let fake = Arc::new(FakeCloud::scripted([(
            Route::OpenAi,
            reply_json(429, json!({"error":{"code":code}}), None),
        )]));
        let failure = OpenAi::new(test_key(), fake)
            .send(
                &PieceRequest {
                    index: 0,
                    pcm: &pcm,
                    language: None,
                    cancel: &cancel,
                },
                &|| Duration::from_secs(100),
            )
            .unwrap_err();
        assert!(matches!(
            failure,
            Failure::NotAccepted { error, again: false, .. } if error.kind == Kind::Quota
        ));
    }
}

#[test]
fn bad_hosts_ports_and_userinfo_are_rejected() {
    let dir = tempdir().unwrap();
    let sample = dir.path().join("a.m4a");
    fs::write(&sample, b"1234").unwrap();
    let cancel = Cancel::new();

    let bad_urls = [
        "http://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
        "https://evil.example/upload",
        "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com:8443",
        "https://user:pass@dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
        "https://aliyuncs.com",
        "https://.aliyuncs.com",
    ];
    for bad in bad_urls {
        let fake = Arc::new(FakeCloud::scripted([(
            Route::Policy,
            reply_json(
                200,
                json!({
                    "data": {
                        "oss_access_key_id": "ak",
                        "policy": "pol",
                        "signature": "sig",
                        "upload_dir": "dir/1",
                        "upload_host": bad,
                        "x_oss_forbid_overwrite": "true",
                        "x_oss_object_acl": "private"
                    }
                }),
                None,
            ),
        )]));
        let lf = LongFile::new(test_key(), Region::Beijing, fake.clone());
        let err = lf
            .upload(&sample, &|| Duration::from_secs(10), &cancel)
            .unwrap_err();
        assert_eq!(err.kind, Kind::Service, "upload_host {bad}");
        assert_eq!(
            fake.count(Route::Upload),
            0,
            "upload must not run for {bad}"
        );

        let fake_poll = Arc::new(FakeCloud::scripted([(
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "SUCCEEDED",
                        "results": [{
                            "subtask_status": "SUCCEEDED",
                            "transcription_url": format!("{bad}/res.json")
                        }]
                    }
                }),
                None,
            ),
        )]));
        let lf2 = LongFile::new(test_key(), Region::Beijing, fake_poll);
        let task = lf2
            .poll("t-host", Duration::from_secs(10), &cancel)
            .unwrap();
        assert!(
            matches!(task, Task::NoLink { .. }),
            "transcription_url {bad}"
        );
    }
}

#[test]
fn upload_refreshes_policy_on_403_and_retries_network_up_to_3_times() {
    let dir = tempdir().unwrap();
    let sample = dir.path().join("a.m4a");
    fs::write(&sample, b"audio-bytes").unwrap();
    let cancel = Cancel::new();

    // 403 重要一次凭证后成功
    let fake_403 = Arc::new(FakeCloud::scripted([
        (
            Route::Upload,
            Outcome::Reply(403, b"Expired".to_vec(), None),
        ),
        (Route::Upload, Outcome::Echo),
    ]));
    let lf = LongFile::new(test_key(), Region::Beijing, fake_403.clone());
    let oss = lf
        .upload(&sample, &|| Duration::from_secs(30), &cancel)
        .unwrap();
    assert!(oss.starts_with("oss://"));
    assert_eq!(fake_403.count(Route::Policy), 2);
    assert_eq!(fake_403.count(Route::Upload), 2);

    // 网络失败重试最多 3 次，第 4 次成功
    let fake_retry = Arc::new(FakeCloud::scripted([
        (Route::Upload, Outcome::NotSent(Fault::Network)),
        (Route::Upload, Outcome::NotSent(Fault::Network)),
        (Route::Upload, Outcome::Unknown(Fault::Network)),
        (Route::Upload, Outcome::Echo),
    ]));
    let lf2 = LongFile::new(test_key(), Region::Beijing, fake_retry.clone());
    lf2.upload(&sample, &|| Duration::from_secs(30), &cancel)
        .unwrap();
    assert_eq!(fake_retry.count(Route::Upload), 4);
    // 凭证不许覆盖同名文件：断在半路、其实传成了的那次会占着旧名，每次都要换名
    let names: std::collections::BTreeSet<_> = fake_retry
        .requests()
        .iter()
        .filter(|r| r.route == Route::Upload)
        .map(|r| {
            let body = String::from_utf8_lossy(&r.body).into_owned();
            let at = body.find("name=\"key\"").unwrap();
            body[at..].lines().nth(2).unwrap().to_owned()
        })
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
}

#[test]
fn a_result_without_sentences_is_never_taken_as_silence() {
    let fetch = |body: Value| {
        let done = json!({ "output": {
            "task_status": "SUCCEEDED",
            "results": [{
                "subtask_status": "SUCCEEDED",
                "transcription_url": "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/a.json"
            }]
        }});
        let fake = Arc::new(FakeCloud::scripted([
            (Route::Poll, reply_json(200, done, None)),
            (Route::Fetch, reply_json(200, body, None)),
        ]));
        let lf = LongFile::new(test_key(), Region::Beijing, fake);
        let cancel = Cancel::new();
        let Task::Done { url, .. } = lf.poll("t", Duration::from_secs(5), &cancel).unwrap() else {
            panic!("expected Done");
        };
        lf.fetch(&url, 0, Duration::from_secs(5), &cancel)
    };
    assert!(fetch(json!({ "transcripts": [] })).is_err());
    assert!(fetch(json!({ "transcripts": [{}] })).is_err());
    let whole = fetch(json!({ "transcripts": [{ "text": "有字没有句子" }] })).unwrap();
    assert_eq!(whole.unwrap().0.utterances[0].text, "有字没有句子");
    let quiet = fetch(json!({ "transcripts": [{ "text": "" }] })).unwrap();
    assert!(quiet.unwrap().0.utterances.is_empty());
}

#[test]
fn fake_cloud_echo_m4a_duration_and_scripted_hook() {
    let echo = Arc::new(FakeCloud::echo());
    assert!(echo.is_simulated());

    let cancel = Cancel::new();
    // 2.5 秒 PCM 编成 AAC M4A 含约 130 ms 编码填充，总长约 2.63 秒 → 往上取整为 3 秒
    let pcm: Vec<i16> = (0..(RATE as usize * 5 / 2))
        .map(|i| ((i as f32 * 0.08).sin() * 6000.0) as i16)
        .collect();

    // OpenAI Echo（英文）
    let mut oa = OpenAi::new(test_key(), echo.clone());
    let oa_ans = oa
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: Some("en"),
                cancel: &cancel,
            },
            &|| Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(oa_ans.used.seconds, Some(3.0));
    assert!(oa_ans.raw.utterances[0].text.contains("Good morning"));

    // Flash Echo（中文）
    let mut fl = Flash::new(test_key(), Region::Beijing, echo.clone());
    let fl_ans = fl
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: Some("zh"),
                cancel: &cancel,
            },
            &|| Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(fl_ans.used.seconds, Some(3.0));
    assert!(fl_ans.raw.utterances[0].text.contains("大家好"));

    // LongFile Echo（解析真实 M4A 时长；先 RUNNING 一次再 SUCCEEDED）
    let dir = tempdir().unwrap();
    let m4a_path = dir.path().join("three.m4a");
    decode::export(
        &mut Memory::new(&pcm, Origin::ZERO),
        0..pcm.len() as u64,
        Format::M4a,
        &m4a_path,
        &cancel,
    )
    .unwrap();
    let lf = LongFile::new(test_key(), Region::Beijing, echo.clone());
    let oss = lf
        .upload(&m4a_path, &|| Duration::from_secs(10), &cancel)
        .unwrap();
    let task_id = lf
        .submit(&oss, &TaskOptions::default(), Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        lf.poll(&task_id, Duration::from_secs(10), &cancel).unwrap(),
        Task::Waiting { running: true }
    );
    let Task::Done { url, used } = lf.poll(&task_id, Duration::from_secs(10), &cancel).unwrap()
    else {
        panic!("expected Done on second poll");
    };
    assert_eq!(used.seconds, Some(3.0));
    let (raw, _) = lf
        .fetch(&url, 0, Duration::from_secs(10), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(raw.utterances.len(), 2);
    assert_eq!(raw.utterances[0].speaker, Some(0));
    assert_eq!(raw.utterances[1].speaker, Some(1));

    // Scripted + Hook + 自定义稿子 + 非 M4A 走 20 秒回退
    let hook_ran = Arc::new(AtomicBool::new(false));
    let hook_flag = Arc::clone(&hook_ran);
    let scripted = Arc::new(
        FakeCloud::scripted([(
            Route::Poll,
            Outcome::Hook(Arc::new(move || {
                hook_flag.store(true, Ordering::SeqCst);
            })),
        )])
        .with_script(vec![ScriptLine {
            speaker: Some(0),
            text: "自定义模拟句。".into(),
        }]),
    );
    assert!(!scripted.is_simulated());
    let raw_dummy = dir.path().join("not-m4a.bin");
    fs::write(&raw_dummy, b"plain-bytes").unwrap();
    let lf2 = LongFile::new(test_key(), Region::Beijing, scripted.clone());
    let oss2 = lf2
        .upload(&raw_dummy, &|| Duration::from_secs(10), &cancel)
        .unwrap();
    let tid2 = lf2
        .submit(&oss2, &TaskOptions::default(), Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        lf2.poll(&tid2, Duration::from_secs(10), &cancel).unwrap(),
        Task::Waiting { running: true }
    );
    assert!(hook_ran.load(Ordering::SeqCst));
    let Task::Done { url, used } = lf2.poll(&tid2, Duration::from_secs(10), &cancel).unwrap()
    else {
        panic!("expected Done");
    };
    assert_eq!(used.seconds, Some(20.0));
    let (raw2, _) = lf2
        .fetch(&url, 0, Duration::from_secs(10), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(raw2.utterances[0].text, "自定义模拟句。");
}

#[test]
fn real_socket_ureq_transport_edge_cases() {
    let transport = UreqTransport::new();

    // 1. 端口没人听 → NotSent(Network)
    let unused_port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let err = transport
        .send(Request {
            method: Method::Get,
            url: &format!("http://127.0.0.1:{unused_port}/none"),
            key: None,
            headers: &[],
            body: Body::Empty,
            timeout: Duration::from_secs(2),
            cancel: None,
        })
        .unwrap_err();
    assert_eq!(err, SendError::NotSent(Fault::Network));

    // 2. 收完请求就断开 → Unknown(Network)
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let drop_server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        // 不回响应直接断开
    });
    let err = transport
        .send(Request {
            method: Method::Post,
            url: &format!("http://127.0.0.1:{port}/v1/audio/transcriptions"),
            key: Some(&test_key()),
            headers: &[],
            body: Body::Bytes(b"hello"),
            timeout: Duration::from_secs(5),
            cancel: None,
        })
        .unwrap_err();
    drop_server.join().unwrap();
    assert_eq!(err, SendError::Unknown(Fault::Network));

    // 3. 慢响应超时 → Unknown(Timeout)
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let slow_server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        thread::sleep(Duration::from_millis(600));
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    });
    let err = transport
        .send(Request {
            method: Method::Post,
            url: &format!("http://127.0.0.1:{port}/slow"),
            key: None,
            headers: &[],
            body: Body::Bytes(b"ping"),
            timeout: Duration::from_millis(150),
            cancel: None,
        })
        .unwrap_err();
    slow_server.join().unwrap();
    assert_eq!(err, SendError::Unknown(Fault::Timeout));

    // 4. Content-Length 对 + Body::File 完整流式发送
    let dir = tempdir().unwrap();
    let payload_path = dir.path().join("upload.bin");
    let file_data: Vec<u8> = (0..128 * 1024).map(|i| (i % 251) as u8).collect();
    fs::write(&payload_path, &file_data).unwrap();
    let head = b"--BOUND\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n";
    let tail = b"\r\n--BOUND--\r\n";
    let expected_len = head.len() + file_data.len() + tail.len();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cl_server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut header_cl = None;
        let mut has_chunked = false;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("content-length:") {
                header_cl = Some(v.trim().parse::<usize>().unwrap());
            }
            if lower.contains("transfer-encoding:") && lower.contains("chunked") {
                has_chunked = true;
            }
        }
        let cl = header_cl.expect("Content-Length must be set");
        assert!(!has_chunked, "must not use chunked transfer encoding");
        let mut received = vec![0u8; cl];
        reader.read_exact(&mut received).unwrap();
        let mut stream = reader.into_inner();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .unwrap();
        (cl, received)
    });

    let resp = transport
        .send(Request {
            method: Method::Post,
            url: &format!("http://127.0.0.1:{port}/oss-upload"),
            key: None,
            headers: &[("Content-Type", "multipart/form-data; boundary=BOUND")],
            body: Body::File {
                head,
                file: &payload_path,
                tail,
            },
            timeout: Duration::from_secs(10),
            cancel: Some(&Cancel::new()),
        })
        .unwrap();
    let (cl, received) = cl_server.join().unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(cl, expected_len);
    let mut expected_body = Vec::with_capacity(expected_len);
    expected_body.extend_from_slice(head);
    expected_body.extend_from_slice(&file_data);
    expected_body.extend_from_slice(tail);
    assert_eq!(received, expected_body);

    // 5. 大文件上传中途取消 → Cancelled
    let big_path = dir.path().join("big.bin");
    let big_data = vec![0x5au8; 8 * 1024 * 1024];
    fs::write(&big_path, &big_data).unwrap();
    let cancel = Cancel::new();
    let cancel_for_server = cancel.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let slow_upload_server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        // 收到开头后触发取消，并故意慢读以便客户端在下一块读文件时察觉取消
        cancel_for_server.cancel();
        thread::sleep(Duration::from_millis(50));
        let mut sink = [0u8; 4096];
        while let Ok(n) = stream.read(&mut sink) {
            if n == 0 {
                break;
            }
        }
    });
    let err = transport
        .send(Request {
            method: Method::Post,
            url: &format!("http://127.0.0.1:{port}/big-upload"),
            key: None,
            headers: &[("Content-Type", "application/octet-stream")],
            body: Body::File {
                head: b"HEAD",
                file: &big_path,
                tail: b"TAIL",
            },
            timeout: Duration::from_secs(10),
            cancel: Some(&cancel),
        })
        .unwrap_err();
    slow_upload_server.join().unwrap();
    assert_eq!(err, SendError::Cancelled);

    // 6. 重定向不跟 + 客户端 with_base 经真套接字把 302 归类为 Unknown
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);
    let redirect_server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let reply = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/redirected\r\nContent-Length: 0\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    let resp = transport
        .send(Request {
            method: Method::Get,
            url: &format!("http://127.0.0.1:{port}/start"),
            key: None,
            headers: &[],
            body: Body::Empty,
            timeout: Duration::from_secs(5),
            cancel: None,
        })
        .unwrap();
    assert_eq!(resp.status, 302);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let mut oa_local = OpenAi::with_base(
        test_key(),
        format!("http://127.0.0.1:{port}"),
        Arc::new(UreqTransport::new()),
    );
    let err = oa_local
        .send(
            &PieceRequest {
                index: 0,
                pcm: &short_pcm(1),
                language: None,
                cancel: &Cancel::new(),
            },
            &|| Duration::from_secs(5),
        )
        .unwrap_err();
    redirect_server.join().unwrap();
    assert!(matches!(err, Failure::Unknown(e) if e.kind == Kind::Service));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[test]
fn debug_and_errors_never_leak_key_or_signatures() {
    let secret_key = "sk-SENTINEL-API-KEY-987654321";
    let secret_sig = "OSS-SENTINEL-SIGNATURE-123456";
    let secret_url_sig = "URL-SENTINEL-TOKEN-555555";

    let fake = Arc::new(FakeCloud::scripted([
        (
            Route::OpenAi,
            reply_json(
                401,
                json!({
                    "error": {
                        "code": format!("bad?{secret_key}"),
                        "message": format!("rejected key {secret_key} at https://api.openai.com")
                    }
                }),
                None,
            ),
        ),
        (
            Route::Policy,
            reply_json(
                200,
                json!({
                    "data": {
                        "oss_access_key_id": "ak-sentinel",
                        "policy": "pol-sentinel",
                        "signature": secret_sig,
                        "upload_dir": "dir/1",
                        "upload_host": "https://dashscope-file-mgr.oss-cn-beijing.aliyuncs.com",
                        "x_oss_forbid_overwrite": "true",
                        "x_oss_object_acl": "private"
                    }
                }),
                None,
            ),
        ),
        (
            Route::Upload,
            Outcome::Reply(
                400,
                format!("<Error><Message>{secret_sig} failed</Message></Error>").into_bytes(),
                None,
            ),
        ),
        (
            Route::Poll,
            reply_json(
                200,
                json!({
                    "output": {
                        "task_status": "SUCCEEDED",
                        "results": [{
                            "subtask_status": "SUCCEEDED",
                            "transcription_url": format!("https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/r.json?Signature={secret_url_sig}")
                        }]
                    }
                }),
                None,
            ),
        ),
    ]));

    let key = Zeroizing::new(secret_key.to_owned());
    let mut oa = OpenAi::new(key.clone(), fake.clone());
    let fl = Flash::new(key.clone(), Region::Beijing, fake.clone());
    let lf = LongFile::new(key, Region::Beijing, fake.clone());

    let cancel = Cancel::new();
    let pcm = short_pcm(1);
    let oa_err = oa
        .send(
            &PieceRequest {
                index: 0,
                pcm: &pcm,
                language: None,
                cancel: &cancel,
            },
            &|| Duration::from_secs(5),
        )
        .unwrap_err();

    let dir = tempdir().unwrap();
    let f = dir.path().join("x.m4a");
    fs::write(&f, b"data").unwrap();
    let upload_err = lf
        .upload(&f, &|| Duration::from_secs(10), &cancel)
        .unwrap_err();
    let poll_res = lf.poll("t-leak", Duration::from_secs(5), &cancel).unwrap();

    let mut texts = vec![
        format!("{oa:?}"),
        format!("{fl:?}"),
        format!("{lf:?}"),
        format!("{oa_err:?}"),
        format!("{upload_err:?}"),
        format!("{upload_err}"),
        format!("{poll_res:?}"),
        format!("{fake:?}"),
    ];
    for req in fake.requests() {
        // RecordedRequest 绝不存 Key
        assert!(!String::from_utf8_lossy(&req.body).contains(secret_key));
        texts.push(format!("{req:?}"));
    }

    for text in &texts {
        assert!(!text.contains(secret_key), "leaked api key in: {text}");
        assert!(!text.contains(secret_url_sig), "leaked url sig in: {text}");
    }
    // 错误文本里也不允许出现 OSS 签名或原网址
    let err_texts = [
        format!("{oa_err:?}"),
        format!("{upload_err:?}"),
        format!("{upload_err}"),
    ];
    for text in &err_texts {
        assert!(
            !text.contains(secret_sig),
            "leaked oss sig in error: {text}"
        );
        assert!(!text.contains("https://"), "leaked url in error: {text}");
    }
}
