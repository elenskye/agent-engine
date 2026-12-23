#![cfg(feature = "samples")]

use engine_audio::{
    Cancel,
    tools::{self, Audio},
};
use engine_core::{
    call::{Keys, LocalHost, Zeroizing},
    spend::Ledger,
};
use serde_json::json;

const TOOL: &str = "audio_transcribe_cloud";

struct TestKeys {
    bailian: bool,
    openai: bool,
}
impl Keys for TestKeys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        match name {
            "bailian" if self.bailian => Some(Zeroizing::new(" fake-bailian ".into())),
            "openai" if self.openai => Some(Zeroizing::new(" fake-openai ".into())),
            _ => Some(Zeroizing::new("   ".into())),
        }
    }
}

#[test]
fn route_keys_and_bad_args_before_file() {
    let kit = tools::toolkit_with(Audio {
        ledger: Ledger::Off,
        ..Default::default()
    });
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    for language in ["zh", "auto", "en"] {
        for service in [None, Some("bailian"), Some("openai")] {
            for speakers in [false, true] {
                for bailian in [false, true] {
                    for openai in [false, true] {
                        let keys = TestKeys { bailian, openai };
                        let mut ctx = host.ctx(&cancel);
                        ctx.keys = &keys;
                        let mut args = json!({"file":"nonexistent-cloud-tool-file.wav","language":language,"speakers":speakers});
                        if let Some(service) = service {
                            args["service"] = json!(service);
                        }
                        let err = kit.call(TOOL, &args, &ctx).unwrap_err();
                        if speakers && service == Some("openai") {
                            assert_eq!(err.kind, "bad_args");
                            continue;
                        }
                        let selected = service.unwrap_or(if speakers || language != "en" {
                            "bailian"
                        } else {
                            "openai"
                        });
                        let (present, other) = if selected == "bailian" {
                            (bailian, openai)
                        } else {
                            (openai, bailian)
                        };
                        if present {
                            assert_eq!(err.kind, "file", "{args}");
                        } else {
                            assert_eq!(err.kind, "auth", "{args}");
                            assert!(err.message.contains(selected));
                            assert_eq!(err.hint.contains("显式指定"), !speakers && other);
                        }
                    }
                }
            }
        }
    }
    let ctx = host.ctx(&cancel);
    for invalid in [
        json!({"file":"none","speaker_count":2}),
        json!({"file":"none","redo_unknown":"1234567890ABCDEF"}),
        json!({"file":"none","redo_unknown":"1234"}),
        json!({"file":"none","redo_unknown":"1234567890abcdeg"}),
        json!({"file":"none","speakers":true,"speaker_count":11}),
    ] {
        assert_eq!(kit.call(TOOL, &invalid, &ctx).unwrap_err().kind, "bad_args");
    }
}

#[test]
fn audio_context() {
    use engine_audio::cloud::Region;
    for region in ["beijing", "singapore"] {
        let settings = json!({"bailian_region":region});
        let audio = Audio::from_context("app", Ledger::Off, settings.as_object().unwrap()).unwrap();
        assert_eq!(audio.region, Region::from_name(region).unwrap());
        assert_eq!(audio.app, "app");
    }
    for invalid in [
        json!({"other":1}),
        json!({"bailian_region":1}),
        json!({"bailian_region":"us"}),
    ] {
        assert!(Audio::from_context("app", Ledger::Off, invalid.as_object().unwrap()).is_err());
    }
}

#[cfg(target_os = "macos")]
mod media {
    use super::*;
    use engine_audio::{
        cloud::{
            Region,
            fake::{FakeCloud, Outcome, Route},
            transport::{Fault, Request, Response, SendError, Transport},
        },
        job::FakeClock,
        plan::Params,
        samples,
    };
    use engine_core::{
        call::{AttachmentContent, Files, Prices, ToolError},
        overrides::Override,
    };
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::{Path, PathBuf},
        sync::Arc,
        time::{Duration, UNIX_EPOCH},
    };

    struct Fixture {
        dir: tempfile::TempDir,
        ledger: Ledger,
        file: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let ledger = Ledger::At(dir.path().join("ledger"));
            let file = dir.path().join("dialogue.wav");
            samples::wav(&file, 16000, 1, &vec![0; 16000 * 4]).unwrap();
            Self { dir, ledger, file }
        }
        fn audio(&self, transport: Arc<dyn Transport>) -> Audio {
            Audio {
                ledger: self.ledger.clone(),
                app: "cloud-test".into(),
                transport: Some(transport),
                // 将合成静音视为有声，测试只关注工具和计费流程。
                vad_params: Some(Params {
                    on: 0.0,
                    off: 0.0,
                    ..Params::DEFAULT
                }),
                clock: Some(Arc::new(FakeClock::default())),
                ..Default::default()
            }
        }
    }

    struct RegionalFake(FakeCloud, Region);
    impl Transport for RegionalFake {
        fn send(&self, request: Request<'_>) -> Result<Response, SendError> {
            let base = match self.1 {
                Region::Singapore => "https://dashscope-intl.aliyuncs.com/",
                Region::Beijing => "https://dashscope.aliyuncs.com/",
            };
            assert!(request.url.starts_with(base));
            assert_eq!(request.key.unwrap().as_str(), "fake-bailian");
            self.0.send(request)
        }
        fn fake_m4a(&self, frames: u64) -> Option<Vec<u8>> {
            self.0.fake_m4a(frames)
        }
    }

    #[test]
    fn quote_call_ledger_cached_and_confirmation() {
        let f = Fixture::new();
        let cloud = Arc::new(RegionalFake(
            FakeCloud::scripted([]).with_fake_encoding(),
            Region::Singapore,
        ));
        let kit = tools::toolkit_with(Audio {
            region: Region::Singapore,
            ..f.audio(cloud.clone())
        });
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: true,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let scans = Cell::new(0);
        let progress = |p: engine_core::call::Progress| {
            if p.message == "检测语音" && p.completed == 0 {
                scans.set(scans.get() + 1);
            }
        };
        ctx.progress = &progress;
        let args = json!({"file":f.file});
        let quote = kit.prepare(TOOL, &args, &ctx).unwrap();
        assert_eq!(quote.quote().unwrap().unit, "second-singapore");
        assert_eq!(quote.quote().unwrap().usd, 4.0 * 6.8e-6);
        assert_eq!(cloud.0.count(Route::Flash), 0);
        assert!(!f.ledger.base().unwrap().exists());
        let mut prices = Prices::new();
        prices.set("bailian", "second-singapore", 1.0);
        ctx.prices = &prices;
        let confirm = kit.prepare(TOOL, &args, &ctx).unwrap();
        assert_eq!(confirm.quote().unwrap().usd, 4.0);
        assert!(confirm.needs_confirm());
        assert_eq!(kit.run(confirm, &ctx).unwrap_err().kind, "denied");
        assert_eq!(cloud.0.count(Route::Flash), 0);

        let mut prices = Prices::new();
        prices.set("bailian", "second-singapore", 0.01);
        ctx.prices = &prices;
        scans.set(0);
        let done = kit.call(TOOL, &args, &ctx).unwrap();
        assert_eq!(scans.get(), 1);
        let usage = done.usage.unwrap();
        assert_eq!(usage.unit, "second-singapore");
        assert_eq!(usage.units, 4.0);
        assert_eq!(usage.usd, 0.04);
        // 模拟服务没报 token，按秒的上界结清
        assert!(usage.estimated);
        let entries = f.ledger.book("audio", "bailian").entries(UNIX_EPOCH);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].app, "cloud-test");
        assert_eq!(entries[0].usd, usage.usd);
        assert_eq!(cloud.0.count(Route::Flash), 1);
        let cached = kit.prepare(TOOL, &args, &ctx).unwrap();
        assert_eq!(cached.quote().unwrap().usd, 0.0);
        let out = kit.run(cached, &ctx).unwrap();
        assert_eq!(out.data["cached"], true);
        assert!(out.usage.is_none());
        assert!(out.text.contains("没有新花费"));
        assert_eq!(cloud.0.count(Route::Flash), 1);
        assert_eq!(scans.get(), 1);
    }

    #[test]
    fn beijing_default_rate_and_endpoint() {
        let f = Fixture::new();
        let cloud = Arc::new(RegionalFake(
            FakeCloud::scripted([]).with_fake_encoding(),
            Region::Beijing,
        ));
        let kit = tools::toolkit_with(f.audio(cloud.clone()));
        let cancel = Cancel::new();
        let host = LocalHost { yes: false };
        let keys = TestKeys {
            bailian: true,
            openai: false,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let args = json!({"file":f.file});
        let prepared = kit.prepare(TOOL, &args, &ctx).unwrap();
        let quote = prepared.quote().unwrap();
        assert_eq!(quote.unit, "second");
        assert_eq!(quote.usd, 4.0 * 5.2e-6);
        let out = kit.run(prepared, &ctx).unwrap();
        assert_eq!(out.usage.unwrap().usd, 4.0 * 5.2e-6);
        assert_eq!(cloud.0.count(Route::Flash), 1);
    }

    #[test]
    fn quoting_repairs_a_damaged_track_cache() {
        use engine_audio::store::{Store, fingerprint_file};
        let f = Fixture::new();
        let cloud = Arc::new(RegionalFake(
            FakeCloud::scripted([]).with_fake_encoding(),
            Region::Beijing,
        ));
        let kit = tools::toolkit_with(f.audio(cloud));
        let cancel = Cancel::new();
        let host = LocalHost { yes: false };
        let keys = TestKeys {
            bailian: true,
            openai: false,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        kit.call(TOOL, &json!({"file":f.file}), &ctx).unwrap();
        let store = Store::at(&f.ledger).unwrap();
        let recording = fingerprint_file(&f.file, &cancel).unwrap();
        let good = store.tracks(&recording).unwrap()[&1];
        let mut bad = good;
        bad.frames -= 4000;
        store.save_track(&recording, 1, bad).unwrap();
        let args = json!({"file":f.file,"fresh":true});
        kit.prepare(TOOL, &args, &ctx).unwrap();
        assert_eq!(store.tracks(&recording).unwrap()[&1], good);
    }

    #[test]
    fn long_file_partial_and_speakers() {
        let f = Fixture::new();
        let clock = Arc::new(FakeClock::default());
        let later = clock.clone();
        let cloud = Arc::new(
            FakeCloud::scripted([(
                Route::Poll,
                Outcome::Hook(Arc::new(move || later.advance(Duration::from_secs(480)))),
            )])
            .with_fake_encoding(),
        );
        let kit = tools::toolkit_with(Audio {
            clock: Some(clock),
            ..f.audio(cloud.clone())
        });
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: false,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let messages = RefCell::new(vec![]);
        let progress = |p: engine_core::call::Progress| messages.borrow_mut().push(p.message);
        ctx.progress = &progress;
        let mut args = json!({"file":f.file,"speakers":true,"speaker_count":2});
        let partial = kit.call(TOOL, &args, &ctx).unwrap();
        assert_eq!(partial.data["status"], "partial");
        assert!(partial.text.contains("百炼还在转"));
        let info = kit
            .call("audio_info", &json!({"file":f.file}), &ctx)
            .unwrap();
        assert!(info.text.contains("百炼还在转"));
        assert_eq!(
            info.data["transcripts"][0]["requests"][0]
                .as_str()
                .unwrap()
                .len(),
            16
        );
        let next = partial.next.unwrap();
        assert_eq!(next["fresh"], false);
        args["after"] = next["after"].clone();
        for message in ["压缩音频", "上传音频", "百炼转写中"] {
            assert!(messages.borrow().iter().any(|m| m == message));
        }
        let done = kit.call(TOOL, &args, &ctx).unwrap();
        assert_eq!(done.data["status"], "done");
        assert_eq!(done.data["speaker_count"], 2);
        assert!(done.text.contains("S1：") && done.text.contains("S2："));
        let AttachmentContent::Bytes(bytes) = &done.attachments[0].content else {
            panic!("missing VTT")
        };
        let vtt = std::str::from_utf8(bytes).unwrap();
        assert!(vtt.contains("<v S1>") && vtt.contains("<v S2>"));
        assert_eq!(cloud.count(Route::Submit), 1);
        assert_eq!(cloud.count(Route::Upload), 1);
    }

    #[test]
    fn unknown_with_usage_and_redo() {
        let f = Fixture::new();
        let cloud = Arc::new(
            FakeCloud::scripted([(Route::OpenAi, Outcome::Unknown(Fault::Timeout))])
                .with_fake_encoding(),
        );
        let kit = tools::toolkit_with(f.audio(cloud.clone()));
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: false,
            openai: true,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let mut args = json!({"file":f.file,"language":"en"});
        let err = kit.call(TOOL, &args, &ctx).unwrap_err();
        assert_eq!(err.kind, "result_unknown");
        assert!(
            err.message
                .contains("00:00–00:04 这一段的转写结果不明：等待云端响应超时")
        );
        let usage = err.usage.unwrap();
        assert!(usage.estimated);
        assert_eq!(usage.units, 4.0);
        assert_eq!(usage.usd, 4.0 * 7.5e-5);
        let info = kit
            .call("audio_info", &json!({"file":f.file}), &ctx)
            .unwrap();
        assert!(info.text.contains("有一次请求结果不明"));
        let id = info.data["transcripts"][0]["requests"][0].as_str().unwrap();
        assert!(err.message.contains(id));
        assert_eq!(
            kit.call(TOOL, &args, &ctx).unwrap_err().kind,
            "result_unknown"
        );
        assert_eq!(cloud.count(Route::OpenAi), 1);
        args["redo_unknown"] = json!(id);
        assert_eq!(kit.call(TOOL, &args, &ctx).unwrap().data["status"], "done");
        assert_eq!(cloud.count(Route::OpenAi), 2);
        let entries = f.ledger.book("audio", "openai").entries(UNIX_EPOCH);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries.iter().filter(|e| e.estimated).count(), 1);
    }

    #[test]
    fn info_tells_a_paid_lost_result_from_an_unclear_one() {
        for charged in [true, false] {
            let f = Fixture::new();
            let mut steps = vec![(Route::Poll, Outcome::Reply(404, vec![], None))];
            if charged {
                let done = task_done(json!({"duration":4}), json!(null));
                let expired = Outcome::Reply(403, vec![], None);
                steps.splice(0..0, [(Route::Poll, done), (Route::Fetch, expired)]);
            }
            let cloud = Arc::new(FakeCloud::scripted(steps).with_fake_encoding());
            let kit = tools::toolkit_with(f.audio(cloud.clone()));
            let host = LocalHost { yes: false };
            let cancel = Cancel::new();
            let mut ctx = host.ctx(&cancel);
            ctx.keys = &BAILIAN;
            let err = kit
                .call(TOOL, &json!({"file":f.file,"speakers":true}), &ctx)
                .unwrap_err();
            assert_eq!((err.kind.as_str(), err.retry), ("result_unknown", false));
            assert_eq!(err.message.contains("已付费"), charged, "{}", err.message);
            assert_eq!(err.hint.contains("钱已经付了"), charged);
            let info = kit
                .call("audio_info", &json!({"file":f.file}), &ctx)
                .unwrap();
            let paid = info.text.contains("有一次已付费、结果取不到");
            assert_eq!(paid, charged);
            assert_eq!(info.text.contains("有一次请求结果不明"), !charged);
        }
    }

    #[test]
    fn a_finished_task_is_not_called_running_and_later_tokens_settle_it() {
        let f = Fixture::new();
        let clock = Arc::new(FakeClock::default());
        let later = clock.clone();
        let expired = Outcome::HookThen(
            Arc::new(move || later.advance(Duration::from_secs(480))),
            Box::new(Outcome::Reply(403, vec![], None)),
        );
        let tokens = json!({"duration":4,"input_tokens":50,"output_tokens":5});
        let cloud = Arc::new(
            FakeCloud::scripted([
                (Route::Poll, task_done(json!({"duration":4}), json!({}))),
                (Route::Fetch, expired),
                (Route::Poll, task_done(tokens, json!({}))),
            ])
            .with_fake_encoding(),
        );
        let kit = tools::toolkit_with(Audio {
            clock: Some(clock),
            ..f.audio(cloud.clone())
        });
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &BAILIAN;
        let messages = RefCell::new(vec![]);
        let progress = |p: engine_core::call::Progress| messages.borrow_mut().push(p.message);
        ctx.progress = &progress;
        let args = json!({"file":f.file,"speakers":true});
        let partial = kit.call(TOOL, &args, &ctx).unwrap();
        assert_eq!(partial.data["status"], "partial");
        messages.borrow_mut().clear();
        let info = kit
            .call("audio_info", &json!({"file":f.file}), &ctx)
            .unwrap();
        for text in [&partial.text, &info.text] {
            assert!(text.contains("已转好、已付费，还没取回结果"), "{text}");
            assert!(!text.contains("还在转"), "{text}");
        }
        assert_eq!(kit.call(TOOL, &args, &ctx).unwrap().data["status"], "done");
        assert!(messages.borrow().iter().any(|m| m == "取回转写结果"));
        assert!(!messages.borrow().iter().any(|m| m == "百炼转写中"));
        assert_eq!(cloud.count(Route::Submit), 1);
        let entries = f.ledger.book("audio", "bailian").entries(UNIX_EPOCH);
        let usd: f64 = entries.iter().map(|e| e.usd).sum();
        assert!((usd - (50.0 * 0.111e-6 + 5.0 * 0.375e-6)).abs() < 1e-12);
    }

    #[test]
    fn prepared_recording_change_is_denied_even_after_other_quote() {
        let f = Fixture::new();
        let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
        let kit = tools::toolkit_with(f.audio(cloud.clone()));
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: true,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let args = json!({"file":f.file});
        let prepared = kit.prepare(TOOL, &args, &ctx).unwrap();
        let _other = kit
            .prepare(TOOL, &json!({"file":f.file,"language":"en"}), &ctx)
            .unwrap();
        samples::wav(&f.file, 16000, 1, &vec![0; 16000 * 3]).unwrap();
        let err = kit.run(prepared, &ctx).unwrap_err();
        assert_eq!(err.kind, "denied");
        assert!(err.message.contains("录音在报价后变了，请重新报价"));
        assert_eq!(cloud.count(Route::Flash), 0);
    }

    #[test]
    fn a_quote_only_runs_with_what_it_was_made_for() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: true,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        // 录音换了：之后又用同样的参数报过价，或报过许多别的价，旧报价都不能用来传新录音。
        for others in [0, 9] {
            let f = Fixture::new();
            let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
            let kit = tools::toolkit_with(f.audio(cloud.clone()));
            let args = json!({"file":f.file});
            let old = kit.prepare(TOOL, &args, &ctx).unwrap();
            samples::wav(&f.file, 16000, 1, &vec![0; 16000 * 3]).unwrap();
            for i in 0..others {
                let other = json!({"file":f.file,"end":format!("0:0{}", 1 + i % 2),"fresh":i > 4});
                let _ = kit.prepare(TOOL, &other, &ctx).unwrap();
            }
            let new = kit.prepare(TOOL, &args, &ctx).unwrap();
            assert_eq!(kit.run(old, &ctx).unwrap_err().kind, "denied");
            assert_eq!(cloud.count(Route::Flash), 0);
            assert_eq!(kit.run(new, &ctx).unwrap().usage.unwrap().units, 3.0);
        }
        // 单价变了也要重新报价。
        let f = Fixture::new();
        let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
        let kit = tools::toolkit_with(f.audio(cloud.clone()));
        let old = kit.prepare(TOOL, &json!({"file":f.file}), &ctx).unwrap();
        let mut prices = Prices::new();
        prices.set("bailian", "second", 0.01);
        ctx.prices = &prices;
        assert_eq!(kit.run(old, &ctx).unwrap_err().kind, "denied");
        assert_eq!(cloud.count(Route::Flash), 0);
    }

    #[test]
    fn running_a_quote_does_not_decode_the_track_twice() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: true,
        };
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        let decodes = Cell::new(0);
        let progress = |p: engine_core::call::Progress| {
            if p.message == "解码音轨" && p.completed == 0 {
                decodes.set(decodes.get() + 1);
            }
        };
        ctx.progress = &progress;
        for store in [true, false] {
            let f = Fixture::new();
            let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
            let mut audio = f.audio(cloud);
            if !store {
                audio.ledger = Ledger::Off;
            }
            let kit = tools::toolkit_with(audio);
            let prepared = kit.prepare(TOOL, &json!({"file":f.file}), &ctx).unwrap();
            decodes.set(0);
            kit.run(prepared, &ctx).unwrap();
            // 只为取要发的那一片读一遍。
            assert_eq!(decodes.get(), 1);
        }
    }

    #[test]
    fn no_store_paid_failure_does_not_retry() {
        for price in [0.01, 0.0] {
            let f = Fixture::new();
            let cloud = Arc::new(
                FakeCloud::scripted([
                    (Route::Fetch, Outcome::Reply(403, vec![], None)),
                    (Route::Fetch, Outcome::Reply(403, vec![], None)),
                ])
                .with_fake_encoding(),
            );
            let kit = tools::toolkit_with(Audio {
                ledger: Ledger::Off,
                ..f.audio(cloud.clone())
            });
            let cancel = Cancel::new();
            let host = LocalHost { yes: false };
            let keys = TestKeys {
                bailian: true,
                openai: false,
            };
            let mut ctx = host.ctx(&cancel);
            ctx.keys = &keys;
            let mut prices = Prices::new();
            for unit in ["second", "input-token", "output-token"] {
                prices.set("bailian", unit, price);
            }
            ctx.prices = &prices;
            let err = kit
                .call(TOOL, &json!({"file":f.file,"speakers":true}), &ctx)
                .unwrap_err();
            assert_eq!(err.kind, "service");
            assert_eq!(err.usage.unwrap().usd > 0.0, price > 0.0);
            assert!(!err.retry);
            assert_eq!(err.hint, "没有留底，再调会从头重新付费。");
            assert_eq!(cloud.count(Route::Submit), 1);
        }
    }

    fn json_reply(body: serde_json::Value) -> Outcome {
        Outcome::Reply(200, body.to_string().into_bytes(), None)
    }
    fn flash_reply(usage: serde_json::Value) -> Outcome {
        json_reply(
            json!({"output":{"sentence":{"text":"你好。","begin_time":0,"end_time":4000,
            "words":[{"text":"你好","punctuation":"。","begin_time":0,"end_time":4000}]}},"usage":usage}),
        )
    }
    fn task_done(top: serde_json::Value, inner: serde_json::Value) -> Outcome {
        json_reply(
            json!({"usage":top,"output":{"task_status":"SUCCEEDED","results":[{
            "subtask_status":"SUCCEEDED","usage":inner,
            "transcription_url":"https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/r.json"}]}}),
        )
    }
    const BAILIAN: TestKeys = TestKeys {
        bailian: true,
        openai: false,
    };
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-12, "{a} != {b}");
    }

    #[test]
    fn overridden_token_prices_reach_the_quote() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        for (second, output, usd) in [
            (None, 1.0, 4.0 * 10.0),
            (Some(0.0), 0.375e-6, 4.0 * 5.2e-6),
            (Some(0.5), 0.375e-6, 2.0),
            (Some(0.0), 0.0, 4.0 * 1.5e-6),
        ] {
            let f = Fixture::new();
            let cloud = Arc::new(
                FakeCloud::scripted([(
                    Route::Flash,
                    flash_reply(json!({"duration":4,"input_tokens":50,"output_tokens":5})),
                )])
                .with_fake_encoding(),
            );
            let kit = tools::toolkit_with(f.audio(cloud.clone()));
            let mut ctx = host.ctx(&cancel);
            ctx.keys = &BAILIAN;
            let mut prices = Prices::new();
            if let Some(second) = second {
                prices.set("bailian", "second", second);
            }
            prices.set("bailian", "output-token", output);
            ctx.prices = &prices;
            let prepared = kit.prepare(TOOL, &json!({"file":f.file}), &ctx).unwrap();
            let quoted = prepared.quote().unwrap().usd;
            assert!((quoted - usd).abs() < 1e-5, "{quoted} != {usd}");
            assert_eq!(prepared.needs_confirm(), usd > 3.0);
            if prepared.needs_confirm() {
                assert_eq!(kit.run(prepared, &ctx).unwrap_err().kind, "denied");
                assert_eq!(cloud.count(Route::Flash), 0);
                continue;
            }
            let usage = kit.run(prepared, &ctx).unwrap().usage.unwrap();
            near(usage.usd, 50.0 * 0.111e-6 + 5.0 * output);
            assert!(usage.usd <= quoted && !usage.estimated);
        }
    }

    #[test]
    fn a_wrong_token_price_is_refused() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let f = Fixture::new();
        let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
        let kit = tools::toolkit_with(f.audio(cloud));
        for wrong in [-1.0, f64::NAN, f64::INFINITY] {
            let mut prices = Prices::new();
            prices.set("bailian", "output-token", wrong);
            prices.set("bailian", "second", 0.01);
            let mut ctx = host.ctx(&cancel);
            ctx.keys = &BAILIAN;
            ctx.prices = &prices;
            let refused = kit.prepare(TOOL, &json!({"file":f.file}), &ctx);
            assert_eq!(refused.err().unwrap().kind, "internal", "{wrong}");
        }
    }

    #[test]
    fn a_task_settles_at_the_token_prices_it_was_sent_with() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let bill = json!({"duration":4,"input_tokens":50,"output_tokens":5});
        for old_state in [false, true] {
            let f = Fixture::new();
            let clock = Arc::new(FakeClock::default());
            let later = clock.clone();
            let cloud = Arc::new(
                FakeCloud::scripted([
                    (
                        Route::Poll,
                        Outcome::Hook(Arc::new(move || later.advance(Duration::from_secs(480)))),
                    ),
                    (Route::Poll, task_done(bill.clone(), json!({}))),
                ])
                .with_fake_encoding(),
            );
            let kit = tools::toolkit_with(Audio {
                clock: Some(clock),
                ..f.audio(cloud.clone())
            });
            let mut ctx = host.ctx(&cancel);
            ctx.keys = &BAILIAN;
            let args = json!({"file":f.file,"speakers":true});
            assert_eq!(
                kit.call(TOOL, &args, &ctx).unwrap().data["status"],
                "partial"
            );
            if old_state {
                // 1.7.0 早先写的状态没有这一项
                let root = f.ledger.base().unwrap().join("engine-audio/transcripts");
                let recording = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
                let state = fs::read_dir(recording)
                    .unwrap()
                    .map(|e| e.unwrap().path().join("state.json"))
                    .find(|p| p.exists())
                    .unwrap();
                let mut v: serde_json::Value =
                    serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
                let paid = v["cloud"]["requests"][0].as_object_mut().unwrap();
                assert!(paid.remove("token_usd").is_some());
                fs::write(&state, v.to_string()).unwrap();
            }
            let mut prices = Prices::new();
            prices.set("bailian", "output-token", 1.0);
            ctx.prices = &prices;
            let prepared = kit.prepare(TOOL, &args, &ctx).unwrap();
            assert_eq!(prepared.quote().unwrap().usd, 0.0);
            assert_eq!(kit.run(prepared, &ctx).unwrap().data["status"], "done");
            assert_eq!(cloud.count(Route::Submit), 1);
            let entries = f.ledger.book("audio", "bailian").entries(UNIX_EPOCH);
            assert_eq!(entries.len(), 1);
            if old_state {
                near(entries[0].usd, 4.0 * 5.2e-6);
                assert!(entries[0].estimated);
            } else {
                near(entries[0].usd, 50.0 * 0.111e-6 + 5.0 * 0.375e-6);
                assert!(!entries[0].estimated);
            }
        }
    }

    #[test]
    fn whatever_the_service_reports_is_settled_or_marked_estimated() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let exact = 50.0 * 0.111e-6 + 5.0 * 0.375e-6;
        let full = json!({"duration":4,"input_tokens":50,"output_tokens":5});
        let tokens = json!({"input_tokens":50,"output_tokens":5});
        let seconds = json!({"duration":3});
        for (top, inner, units, usd, estimated) in [
            (tokens.clone(), json!({}), 4.0, exact, false),
            (seconds.clone(), full, 3.0, exact, false),
            (seconds.clone(), tokens, 3.0, exact, false),
            (seconds, json!({}), 3.0, 3.0 * 5.2e-6, true),
            (json!({}), json!({}), 4.0, 4.0 * 5.2e-6, true),
        ] {
            for speakers in [false, true] {
                let f = Fixture::new();
                let reply = if speakers {
                    (Route::Poll, task_done(top.clone(), inner.clone()))
                } else {
                    let mut body = json!({"output":{"text":"你好。","usage":inner}});
                    body["usage"] = top.clone();
                    (Route::Flash, json_reply(body))
                };
                let cloud = Arc::new(FakeCloud::scripted([reply]).with_fake_encoding());
                let kit = tools::toolkit_with(f.audio(cloud));
                let mut ctx = host.ctx(&cancel);
                ctx.keys = &BAILIAN;
                let args = json!({"file":f.file,"speakers":speakers});
                let usage = kit.call(TOOL, &args, &ctx).unwrap().usage.unwrap();
                near(usage.usd, usd);
                assert_eq!(usage.units, units);
                assert_eq!(usage.estimated, estimated, "{top} {inner}");
                let entries = f.ledger.book("audio", "bailian").entries(UNIX_EPOCH);
                near(entries[0].usd, usd);
            }
        }
    }

    #[test]
    fn a_quote_is_not_run_by_a_kit_with_another_ledger() {
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &BAILIAN;
        let f = Fixture::new();
        let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
        let elsewhere = Ledger::At(f.dir.path().join("elsewhere"));
        for (from, to) in [
            (f.ledger.clone(), Ledger::Off),
            (Ledger::Off, f.ledger.clone()),
            (f.ledger.clone(), elsewhere),
        ] {
            let kit = |ledger| {
                tools::toolkit_with(Audio {
                    ledger,
                    ..f.audio(cloud.clone())
                })
            };
            let prepared = kit(from)
                .prepare(TOOL, &json!({"file":f.file}), &ctx)
                .unwrap();
            assert_eq!(kit(to).run(prepared, &ctx).unwrap_err().kind, "denied");
        }
        assert_eq!(cloud.count(Route::Flash), 0);
        assert!(
            !f.dir
                .path()
                .join("ledger/engine-audio/transcripts")
                .exists()
        );
    }

    #[test]
    fn a_damaged_track_cache_does_not_shorten_a_long_file() {
        use engine_audio::store::{Store, fingerprint_file};
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &BAILIAN;
        let f = Fixture::new();
        let cloud = Arc::new(FakeCloud::scripted([]).with_fake_encoding());
        let kit = tools::toolkit_with(f.audio(cloud));
        let args = json!({"file":f.file,"speakers":true});
        assert_eq!(
            kit.call(TOOL, &args, &ctx).unwrap().data["duration_ms"],
            4000
        );
        let store = Store::at(&f.ledger).unwrap();
        let recording = fingerprint_file(&f.file, &cancel).unwrap();
        let good = store.tracks(&recording).unwrap()[&1];
        for frames in [16000, 80000] {
            let mut bad = good;
            bad.frames = frames;
            store.save_track(&recording, 1, bad).unwrap();
            let fresh = json!({"file":f.file,"speakers":true,"fresh":true});
            let done = kit.call(TOOL, &fresh, &ctx).unwrap();
            assert_eq!(done.data["duration_ms"], 4000);
            assert_eq!(store.tracks(&recording).unwrap()[&1], good);
        }
    }

    struct ExampleFiles(PathBuf);
    impl Files for ExampleFiles {
        fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
            fs::read(self.0.join(Path::new(path).file_name().unwrap()))
                .map_err(|_| ToolError::of("file"))
        }
    }

    #[test]
    fn cloud_manifest_examples() {
        let f = Fixture::new();
        for lang in ["zh", "en"] {
            samples::wav(
                &f.dir.path().join(format!("dialogue-{lang}.wav")),
                16000,
                1,
                &vec![0; 30 * 16000],
            )
            .unwrap();
        }
        let cloud = Arc::new(FakeCloud::echo().with_fake_encoding());
        let kit = tools::toolkit_with(f.audio(cloud));
        let overrides = kit
            .manifest()
            .iter()
            .filter(|spec| spec.name != TOOL)
            .map(|spec| {
                (
                    spec.name.clone(),
                    Override {
                        disabled: true,
                        ..Default::default()
                    },
                )
            })
            .collect();
        let kit = kit.with_overrides(&overrides).unwrap();
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let keys = TestKeys {
            bailian: true,
            openai: true,
        };
        let files = ExampleFiles(f.dir.path().to_owned());
        let mut ctx = host.ctx(&cancel);
        ctx.keys = &keys;
        ctx.files = &files;
        kit.check_examples(&ctx).unwrap();
        assert!(
            f.ledger
                .book("audio", "bailian")
                .entries(UNIX_EPOCH)
                .is_empty()
        );
        assert!(
            f.ledger
                .book("audio", "openai")
                .entries(UNIX_EPOCH)
                .is_empty()
        );
    }
}
