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
        assert!(!usage.estimated);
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
            prices.set("bailian", "second", price);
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
