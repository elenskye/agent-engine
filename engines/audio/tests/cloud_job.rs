#![cfg(all(feature = "cloud", feature = "samples"))]

use engine_audio::{
    Cancel, Error,
    backend::Identity,
    cloud::{
        Flash, LongFile, OpenAi, Region,
        fake::{FakeCloud, Outcome as Reply, Route as Http},
        flash_identity, long_identity, openai_identity,
        pay::{Payer, Rate, Route},
    },
    job::{self, Clock, Deadline, FakeClock, Job, Outcome},
    pcm::Memory,
    plan::{self, Piece, Plan},
    store::{FaultPoint, Settings, Store},
    time::{Origin, RATE},
};
use engine_core::{
    call::{Usage, Zeroizing},
    spend::Ledger,
};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};
use tempfile::TempDir;

struct Fixture {
    root: PathBuf,
    _temp: Option<TempDir>,
    source: PathBuf,
    store: Store,
    ledger: Ledger,
    settings: Settings,
    identity: Identity,
    plan: Plan,
    clock: Arc<FakeClock>,
    cloud: Arc<FakeCloud>,
    cancel: Cancel,
    price: f64,
    tokens: Option<[f64; 2]>,
    change_on_open: bool,
}

impl Fixture {
    fn new(identity: Identity, cloud: Arc<FakeCloud>, pieces: usize) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().to_path_buf();
        let mut fixture = Self::at(path, identity, cloud, pieces);
        fixture._temp = Some(root);
        fixture
    }
    fn at(root: PathBuf, identity: Identity, cloud: Arc<FakeCloud>, pieces: usize) -> Self {
        let source = root.join("source");
        if !source.exists() {
            fs::write(&source, b"source").unwrap();
        }
        let ledger = Ledger::At(root.clone());
        let store = Store::at(&ledger).unwrap();
        let settings = Settings {
            recording: "a".repeat(64),
            route: identity.route.clone(),
            model: identity.model.clone(),
            region: identity.region.clone(),
            track: 1,
            range: None,
            language: None,
            speakers: identity.max_piece.is_none(),
            speaker_count: None,
        };
        let mut plan = plan::long_file(Origin::ZERO, [0, pieces as u64 * u64::from(RATE)]);
        if identity.max_piece.is_some() {
            plan.vad = "fake".into();
            plan.pieces = (0..pieces as u64)
                .map(|i| {
                    let frames = [i * u64::from(RATE), (i + 1) * u64::from(RATE)];
                    Piece {
                        frames,
                        cut: [None, None],
                        speech: vec![frames],
                    }
                })
                .collect();
        }
        Self {
            root,
            _temp: None,
            source,
            ledger,
            store,
            settings,
            identity,
            plan,
            clock: Arc::new(FakeClock::default()),
            cloud,
            cancel: Cancel::new(),
            price: 0.01,
            tokens: None,
            change_on_open: false,
        }
    }
    fn rate(&self) -> Rate {
        Rate {
            service: self.settings.route.clone(),
            unit: "second".into(),
            usd_per_unit: self.price,
            tokens: self.tokens,
        }
    }
    fn job<'a>(&'a self, store: Option<&'a Store>, after: Option<&'a str>, fresh: bool) -> Job<'a> {
        Job {
            store,
            settings: self.settings.clone(),
            source: &self.source,
            fresh,
            after,
            deadline: Deadline::new(self.clock.as_ref(), self.clock.now()),
            cancel: &self.cancel,
            progress: &|_, _| {},
        }
    }
    fn quote(&self, after: Option<&str>, fresh: bool, redo: Option<&str>) -> Result<Usage, Error> {
        job::quote(
            &self.job(Some(&self.store), after, fresh),
            &mut |_| Ok(self.plan.clone()),
            &self.identity,
            &self.rate(),
            redo,
        )
    }
    fn run(
        &self,
        store: Option<&Store>,
        after: Option<&str>,
        fresh: bool,
        redo: Option<&str>,
        quoted: f64,
    ) -> (Result<Outcome, Error>, Usage) {
        let mut flash = Flash::new(
            Zeroizing::new("fake".into()),
            Region::Beijing,
            self.cloud.clone(),
        );
        let mut openai = OpenAi::new(Zeroizing::new("fake".into()), self.cloud.clone());
        let long = LongFile::new(
            Zeroizing::new("fake".into()),
            Region::Beijing,
            self.cloud.clone(),
        );
        let route = if self.identity.max_piece.is_none() {
            Route::Long {
                file: &long,
                count: None,
            }
        } else if self.identity.route == "openai" {
            Route::Pieces(&mut openai)
        } else {
            Route::Pieces(&mut flash)
        };
        let book = if store.is_some() {
            &self.ledger
        } else {
            &Ledger::Off
        }
        .book("audio", &self.settings.route);
        let mut hold = book.hold(quoted, true).unwrap();
        let rate = self.rate();
        let mut payer = Payer {
            route,
            spent: rate.actual(0.0),
            sent: false,
            rate,
            book,
            app: "test".into(),
            hold: &mut hold,
            quoted,
            redo,
        };
        let pcm = vec![100; self.plan.range[1] as usize];
        let result = job::run_paid(
            &self.job(store, after, fresh),
            &mut || {
                if self.change_on_open {
                    fs::write(&self.source, b"changed during encoding").unwrap();
                }
                Ok(Box::new(Memory::new(&pcm, self.plan.origin)))
            },
            &mut |_| Ok(self.plan.clone()),
            &mut payer,
        );
        (result, payer.spent)
    }
    fn state_path(&self) -> PathBuf {
        self.root
            .join("engine-audio/transcripts")
            .join(&self.settings.recording)
            .join(format!("{}-1/state.json", self.settings.fingerprint()))
    }
    fn money(&self) -> f64 {
        self.ledger
            .book("audio", &self.settings.route)
            .entries(UNIX_EPOCH)
            .iter()
            .map(|e| e.usd)
            .sum()
    }
    fn requests(&self) -> usize {
        self.cloud.count(if self.identity.max_piece.is_none() {
            Http::Submit
        } else if self.settings.route == "openai" {
            Http::OpenAi
        } else {
            Http::Flash
        })
    }
}
fn echo() -> Arc<FakeCloud> {
    Arc::new(FakeCloud::scripted([]).with_fake_encoding())
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}
fn done(out: Result<Outcome, Error>) -> engine_audio::store::Transcript {
    match out.unwrap() {
        Outcome::Done { transcript, .. } => transcript,
        other => panic!("{other:?}"),
    }
}

#[test]
fn precisions_end_to_end() {
    for identity in [
        flash_identity(Region::Beijing),
        openai_identity(),
        long_identity(Region::Beijing),
    ] {
        let f = Fixture::new(identity, echo(), 2);
        let quote = f.quote(None, false, None).unwrap().usd;
        let (out, usage) = f.run(Some(&f.store), None, false, None, quote);
        let transcript = done(out);
        assert!(!transcript.segments.is_empty());
        close(f.money(), usage.usd);
        assert!(!usage.estimated);
        close(f.quote(None, false, None).unwrap().usd, 0.0);
        let previous = f.requests();
        let (out, usage) = f.run(Some(&f.store), None, false, None, 0.0);
        assert_eq!(done(out), transcript);
        close(usage.usd, 0.0);
        assert_eq!(f.requests(), previous);
    }
}

#[test]
fn interruption_matrix() {
    use FaultPoint::*;
    // 点、首次请求数、首次账本秒数、恢复请求数、是否结果不明。
    let pieces = [
        (Paid, 0, 0, 1, false),
        (Begin, 0, 0, 0, true),
        (Settle, 0, 1, 0, true),
        (Send, 0, 1, 0, true),
        (Append, 1, 1, 0, true),
        (Answered, 1, 1, 0, false),
        (Finish, 1, 1, 0, false),
        (Settled, 1, 1, 0, false),
    ];
    let long = [
        (Upload, 0, 0, 1, false),
        (Paid, 0, 0, 1, false),
        (Begin, 0, 0, 0, true),
        (Settle, 0, 1, 0, true),
        (Send, 0, 1, 0, true),
        (Task, 1, 1, 0, true),
        (Billed, 1, 1, 0, false),
        (Append, 1, 1, 0, false),
        (Answered, 1, 1, 0, false),
        (Finish, 1, 1, 0, false),
        (Settled, 1, 1, 0, false),
    ];
    for (identity, rows) in [
        (flash_identity(Region::Beijing), pieces.as_slice()),
        (long_identity(Region::Beijing), long.as_slice()),
    ] {
        let baseline = Fixture::new(identity.clone(), echo(), 1);
        let expected = done(
            baseline
                .run(Some(&baseline.store), None, false, None, 0.01)
                .0,
        )
        .segments;
        for &(point, sent, billed, additional, unknown) in rows {
            let f = Fixture::new(identity.clone(), echo(), 1);
            let interrupted = f.store.clone().with_fault(move |p| {
                if p == point {
                    Err(Error::Internal("强退".into()))
                } else {
                    Ok(())
                }
            });
            let (out, _) = f.run(Some(&interrupted), None, false, None, 0.01);
            assert!(out.is_err(), "{point:?}: {out:?}");
            assert_eq!(f.requests(), sent, "{point:?}");
            close(f.money(), billed as f64 * 0.01);
            drop(interrupted);
            let reopened = Store::at(&f.ledger).unwrap();
            let out = f.run(Some(&reopened), None, false, None, 0.01).0;
            if unknown {
                assert!(
                    matches!(out, Err(Error::ResultUnknown { .. })),
                    "{point:?}: {out:?}"
                );
                close(f.money(), billed as f64 * 0.01);
            } else {
                assert_eq!(done(out).segments, expected, "{point:?}");
                close(f.money(), 0.01);
            }
            assert_eq!(f.requests(), sent + additional, "{point:?}");
        }
    }
}

fn scripted(steps: impl IntoIterator<Item = (Http, Reply)>) -> Arc<FakeCloud> {
    Arc::new(FakeCloud::scripted(steps).with_fake_encoding())
}
fn response(status: u16, body: serde_json::Value) -> Reply {
    Reply::Reply(status, body.to_string().into_bytes(), None)
}
fn edit_state(f: &Fixture, edit: impl FnOnce(&mut serde_json::Value)) {
    let path = f.state_path();
    let mut value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn unknown_redo_is_bound_to_one_request_even_with_damaged_plans() {
    use engine_audio::cloud::transport::Fault;
    for damage in ["none", "plan", "merge"] {
        let f = Fixture::new(
            flash_identity(Region::Beijing),
            scripted([
                (Http::Flash, Reply::Unknown(Fault::Timeout)),
                (Http::Flash, Reply::Unknown(Fault::Network)),
            ]),
            1,
        );
        let (out, usage) = f.run(Some(&f.store), None, false, None, 0.01);
        let Err(Error::ResultUnknown { id, .. }) = out else {
            panic!("{out:?}")
        };
        close(usage.usd, 0.01);
        assert_eq!(id.len(), 16);
        assert!(
            id.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        );
        match damage {
            "plan" => fs::write(f.state_path().with_file_name("plan.json"), b"{").unwrap(),
            "merge" => edit_state(&f, |v| v["merge_version"] = 0.into()),
            _ => {}
        }
        assert!(matches!(
            f.quote(None, true, Some("wrong")),
            Err(Error::ResultUnknown { .. })
        ));
        assert!(matches!(
            f.run(Some(&f.store), None, true, None, 0.01).0,
            Err(Error::ResultUnknown { .. })
        ));
        assert_eq!(f.requests(), 1);
        let (out, _) = f.run(Some(&f.store), None, true, Some(&id), 0.01);
        let Err(Error::ResultUnknown { id: next, .. }) = out else {
            panic!("{out:?}")
        };
        assert_ne!(id, next);
        assert!(matches!(
            f.run(Some(&f.store), None, true, Some(&id), 0.01).0,
            Err(Error::ResultUnknown { .. })
        ));
        assert_eq!(f.requests(), 2);
        done(f.run(Some(&f.store), None, true, Some(&next), 0.01).0);
        assert_eq!(f.requests(), 3);
        close(f.money(), 0.03);
        done(f.run(Some(&f.store), None, false, Some(&next), 0.0).0);
        assert_eq!(f.requests(), 3);
    }
}

#[test]
fn retries_and_definite_rejection() {
    use engine_audio::cloud::transport::Fault;
    use serde_json::json;
    for (steps, requests, elapsed, error) in [
        (
            vec![
                Reply::Reply(429, b"{}".to_vec(), Some(Duration::from_secs(5))),
                Reply::NotSent(Fault::Network),
                response(429, json!({})),
            ],
            4,
            11,
            None,
        ),
        (
            vec![
                Reply::NotSent(Fault::Network),
                Reply::NotSent(Fault::Network),
                Reply::NotSent(Fault::Network),
                Reply::NotSent(Fault::Network),
            ],
            4,
            7,
            Some("network"),
        ),
        (
            vec![response(429, json!({"code":"Arrearage"}))],
            1,
            0,
            Some("quota"),
        ),
        (vec![response(401, json!({}))], 1, 0, Some("auth")),
    ] {
        let f = Fixture::new(
            flash_identity(Region::Beijing),
            scripted(steps.into_iter().map(|step| (Http::Flash, step))),
            1,
        );
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
        assert_eq!(f.requests(), requests);
        assert_eq!(f.clock.now(), Duration::from_secs(elapsed));
        if let Some(error) = error {
            assert_eq!(out.unwrap_err().kind(), error);
            close(f.money(), 0.0);
            close(spent.usd, 0.0);
            assert!(!spent.estimated);
            close(f.quote(None, false, None).unwrap().usd, 0.01);
        } else {
            done(out);
            close(f.money(), 0.01);
            close(spent.usd, 0.01);
        }
    }
}

#[test]
fn quote_remaining_and_price_race() {
    let clock = Arc::new(FakeClock::default());
    let late = clock.clone();
    let mut f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(
            Http::Flash,
            Reply::Hook(Arc::new(move || late.advance(Duration::from_secs(400)))),
        )]),
        2,
    );
    f.clock = clock;
    close(f.quote(None, false, None).unwrap().usd, 0.02);
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
    let Outcome::Partial { next, .. } = out.unwrap() else {
        panic!("expected partial")
    };
    close(spent.usd, 0.01);
    close(f.quote(Some(&next.after), false, None).unwrap().usd, 0.01);
    let (out, spent) = f.run(Some(&f.store), Some(&next.after), false, None, 0.01);
    done(out);
    close(spent.usd, 0.01);
    close(f.money(), 0.02);
    close(f.quote(None, false, None).unwrap().usd, 0.0);
    f.store.forget(&f.settings.recording).unwrap();
    let (out, _) = f.run(Some(&f.store), None, false, None, 0.0);
    assert!(matches!(out, Err(Error::Denied(_))));
    assert_eq!(f.requests(), 2);
}

/// 1.7.0 的游标没写分段规则，段数对不上新的合并：从第 1 段重新交，已转的片不重转、不再收费。
#[test]
fn a_cursor_from_older_segment_rules_starts_over_without_paying_again() {
    for old in [false, true] {
        let clock = Arc::new(FakeClock::default());
        let late = clock.clone();
        let mut f = Fixture::new(
            flash_identity(Region::Beijing),
            scripted([(
                Http::Flash,
                Reply::Hook(Arc::new(move || late.advance(Duration::from_secs(400)))),
            )]),
            2,
        );
        f.clock = clock;
        let (out, _) = f.run(Some(&f.store), None, false, None, 0.02);
        let Outcome::Partial {
            next, id, segments, ..
        } = out.unwrap()
        else {
            panic!("expected partial")
        };
        assert!(!segments.is_empty());
        let start = if old { 0 } else { segments.len() };
        // 旧版数出来的可能比现在多
        let after = if old { format!("{id}.9") } else { next.after };
        close(f.quote(Some(&after), false, None).unwrap().usd, 0.01);
        // 第二次转完；第三次是没收到回复、原样再调
        for price in [0.01, 0.0] {
            let (out, spent) = f.run(Some(&f.store), Some(&after), false, None, price);
            let Outcome::Done { from, .. } = out.unwrap() else {
                panic!("expected done")
            };
            assert_eq!(from, start, "{after}");
            close(spent.usd, price);
        }
        close(f.money(), 0.02);
        for bad in [format!("{id}.x.1"), format!("{id}.2.x"), id] {
            assert!(matches!(
                f.quote(Some(&bad), false, None),
                Err(Error::StaleCursor)
            ));
        }
    }
}

#[test]
fn pending_task_and_migration() {
    for damage in ["none", "plan", "merge"] {
        let clock = Arc::new(FakeClock::default());
        let late = clock.clone();
        let mut f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([(
                Http::Poll,
                Reply::Hook(Arc::new(move || late.advance(Duration::from_secs(470)))),
            )]),
            1,
        );
        f.clock = clock;
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
        let Outcome::Partial {
            note: Some("百炼还在转"),
            next,
            ..
        } = out.unwrap()
        else {
            panic!("expected waiting")
        };
        close(spent.usd, 0.01);
        assert_eq!(f.store.clear(None, true).unwrap()[0].cleared.kept, 1);
        match damage {
            "plan" => fs::write(f.state_path().with_file_name("plan.json"), b"{").unwrap(),
            "merge" => edit_state(&f, |v| v["merge_version"] = 0.into()),
            _ => {}
        }
        close(f.quote(Some(&next.after), false, None).unwrap().usd, 0.0);
        let (out, spent) = f.run(Some(&f.store), Some(&next.after), false, None, 0.0);
        done(out);
        close(spent.usd, 0.0);
        close(f.money(), 0.01);
        assert_eq!(f.requests(), 1);
        assert_eq!(f.cloud.count(Http::Upload), 1);
    }
}

#[test]
fn upload_resume_expiry_and_rejection() {
    use serde_json::json;
    let clock = Arc::new(FakeClock::default());
    let late = clock.clone();
    let mut f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Upload,
            Reply::Hook(Arc::new(move || late.advance(Duration::from_secs(400)))),
        )]),
        1,
    );
    f.clock = clock;
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
    assert!(matches!(
        out,
        Ok(Outcome::Partial {
            note: Some("已上传，还没交任务"),
            ..
        })
    ));
    close(spent.usd, 0.0);
    assert_eq!(f.requests(), 0);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Upload), 1);

    let clock = Arc::new(FakeClock::default());
    let late = clock.clone();
    let mut f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Upload,
            Reply::Hook(Arc::new(move || late.advance(Duration::from_secs(400)))),
        )]),
        1,
    );
    f.clock = clock;
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Ok(Outcome::Partial { .. })
    ));
    edit_state(&f, |v| v["cloud"]["upload"]["expires"] = 0.into());
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Upload), 2);

    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Submit, response(401, json!({})))]),
        1,
    );
    assert_eq!(
        f.run(Some(&f.store), None, false, None, 0.01)
            .0
            .unwrap_err()
            .kind(),
        "auth"
    );
    close(f.money(), 0.0);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Upload), 2);
}

#[test]
fn task_results_and_accounting() {
    use serde_json::json;
    for status in ["FAILED", "CANCELED"] {
        let f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([(
                Http::Poll,
                response(200, json!({"output":{"task_status":status}})),
            )]),
            1,
        );
        assert!(matches!(
            f.run(Some(&f.store), None, false, None, 0.01).0,
            Err(Error::CloudTaskFailed(_))
        ));
        close(f.money(), 0.0);
        done(f.run(Some(&f.store), None, false, None, 0.01).0);
        close(f.money(), 0.01);
        assert_eq!(f.requests(), 2);
    }
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Poll,
            response(
                200,
                json!({
                    "output":{"task_status":"FAILED","code":"SUCCESS_WITH_NO_VALID_FRAGMENT"},"usage":{"duration":1}
                }),
            ),
        )]),
        1,
    );
    assert!(
        done(f.run(Some(&f.store), None, false, None, 0.01).0)
            .segments
            .is_empty()
    );
    close(f.money(), 0.01);

    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Fetch, response(403, json!({})))]),
        1,
    );
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Fetch), 2);
    assert_eq!(f.requests(), 1);

    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([
            (Http::Fetch, response(403, json!({}))),
            (Http::Fetch, response(403, json!({}))),
        ]),
        1,
    );
    assert!(
        f.run(Some(&f.store), None, false, None, 0.01)
            .0
            .unwrap_err()
            .retry()
    );
    close(f.quote(None, false, None).unwrap().usd, 0.0);
    done(f.run(Some(&f.store), None, false, None, 0.0).0);
    assert_eq!(f.requests(), 1);
    close(f.money(), 0.01);
}

#[test]
fn clear_pending_and_forget() {
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(
            Http::Flash,
            Reply::Unknown(engine_audio::cloud::transport::Fault::Timeout),
        )]),
        1,
    );
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Err(Error::ResultUnknown { .. })
    ));
    let rows = f.store.clear(None, true).unwrap();
    assert_eq!(rows[0].cleared.kept, 1);
    assert_eq!(rows[0].cleared.removed, 0);
    assert_eq!(f.store.forget(&f.settings.recording).unwrap().removed, 1);
    close(f.money(), 0.01);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    close(f.money(), 0.02);
}

#[test]
fn poll_network_timeout_cancel_and_continue() {
    use engine_audio::cloud::transport::Fault;
    let clock = Arc::new(FakeClock::default());
    let late = clock.clone();
    let mut f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Poll,
            Reply::HookThen(
                Arc::new(move || late.advance(Duration::from_secs(470))),
                Box::new(Reply::NotSent(Fault::Network)),
            ),
        )]),
        1,
    );
    f.clock = clock;
    assert_eq!(
        f.run(Some(&f.store), None, false, None, 0.01)
            .0
            .unwrap_err()
            .kind(),
        "network"
    );
    close(f.quote(None, false, None).unwrap().usd, 0.0);
    done(f.run(Some(&f.store), None, false, None, 0.0).0);
    assert_eq!(f.requests(), 1);
    close(f.money(), 0.01);

    let cancel = Cancel::new();
    let trigger = cancel.clone();
    let mut f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Poll, Reply::Hook(Arc::new(move || trigger.cancel())))]),
        1,
    );
    f.cancel = cancel;
    assert_eq!(
        f.run(Some(&f.store), None, false, None, 0.01)
            .0
            .unwrap_err()
            .kind(),
        "cancelled"
    );
    f.cancel = Cancel::new();
    done(f.run(Some(&f.store), None, false, None, 0.0).0);
    assert_eq!(f.requests(), 1);
    close(f.money(), 0.01);
}

#[test]
fn slow_upload_times_out_and_reuploads() {
    use engine_audio::cloud::transport::Fault;
    let clock = Arc::new(FakeClock::default());
    let late = clock.clone();
    let mut f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Upload,
            Reply::HookThen(
                Arc::new(move || late.advance(Duration::from_secs(470))),
                Box::new(Reply::Unknown(Fault::Timeout)),
            ),
        )]),
        1,
    );
    f.clock = clock;
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
    assert!(matches!(out, Err(Error::Timeout(_))));
    close(spent.usd, 0.0);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Upload), 2);
    assert_eq!(f.requests(), 1);
}

#[test]
fn unknown_without_store_and_corrupt_state() {
    use engine_audio::cloud::transport::Fault;
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(Http::Flash, Reply::Unknown(Fault::Network))]),
        1,
    );
    let err = f.run(None, None, false, None, 0.01).0.unwrap_err();
    assert_eq!(err.kind(), "result_unknown");
    assert!(err.hint().contains("没有留底"));
    assert!(f.store.list().unwrap().is_empty());

    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(Http::Flash, Reply::Unknown(Fault::Network))]),
        1,
    );
    assert!(f.run(Some(&f.store), None, false, None, 0.01).0.is_err());
    fs::write(f.state_path(), b"{").unwrap();
    assert!(matches!(f.quote(None, true, None), Err(Error::Internal(_))));
    assert!(matches!(
        f.run(Some(&f.store), None, true, None, 0.01).0,
        Err(Error::Internal(_))
    ));
    assert_eq!(f.requests(), 1);
    assert_eq!(f.store.forget(&f.settings.recording).unwrap().removed, 1);
}

#[cfg(unix)]
#[test]
fn paid_worker() {
    let Some(root) = std::env::var_os("T4_PAID_WORKER") else {
        return;
    };
    let root = PathBuf::from(root);
    let mode = std::env::var("T4_PAID_MODE").unwrap();
    let marker = root.join("sent");
    let is_long = std::env::var_os("T4_PAID_LONG").is_some();
    let identity = if is_long {
        long_identity(Region::Beijing)
    } else {
        flash_identity(Region::Beijing)
    };
    let cloud = scripted([(
        if is_long { Http::Submit } else { Http::Flash },
        Reply::Hook(Arc::new(move || fs::write(&marker, b"1").unwrap())),
    )]);
    let fixture = Fixture::at(root.clone(), identity, cloud, 1);
    let store = fixture.store.clone().with_fault(move |point| {
        if mode == "hold" && point == FaultPoint::Send {
            fs::write(root.join("ready"), b"1").unwrap();
            for _ in 0..1000 {
                if root.join("release").exists() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("parent did not release");
        }
        if (mode == "before" && point == FaultPoint::Send)
            || (mode == "after"
                && point
                    == if is_long {
                        FaultPoint::Task
                    } else {
                        FaultPoint::Append
                    })
        {
            std::process::abort();
        }
        Ok(())
    });
    done(fixture.run(Some(&store), None, false, None, 0.01).0);
}

#[cfg(unix)]
#[test]
fn real_abort_and_concurrent_processes() {
    use std::{
        os::unix::process::ExitStatusExt,
        process::{Command, Stdio},
    };
    for (is_long, mode) in [
        (false, "before"),
        (false, "after"),
        (true, "before"),
        (true, "after"),
        (false, "hold"),
    ] {
        let f = Fixture::new(
            if is_long {
                long_identity(Region::Beijing)
            } else {
                flash_identity(Region::Beijing)
            },
            echo(),
            1,
        );
        let mut command = Command::new(std::env::current_exe().unwrap());
        if is_long {
            command.env("T4_PAID_LONG", "1");
        } else {
            command.env_remove("T4_PAID_LONG");
        }
        let mut child = command
            .args(["--exact", "paid_worker"])
            .env("T4_PAID_WORKER", &f.root)
            .env("T4_PAID_MODE", mode)
            .current_dir(&f.root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        if mode == "hold" {
            for _ in 0..1000 {
                if f.root.join("ready").exists() {
                    break;
                }
                if let Some(status) = child.try_wait().unwrap() {
                    panic!("child exited: {status}");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(f.root.join("ready").exists());
            assert!(matches!(
                f.run(Some(&f.store), None, false, None, 0.01).0,
                Err(Error::Busy)
            ));
            assert_eq!(f.requests(), 0);
            fs::write(f.root.join("release"), b"1").unwrap();
            assert!(child.wait().unwrap().success());
            done(f.run(Some(&f.store), None, false, None, 0.0).0);
            assert!(f.root.join("sent").exists());
        } else {
            assert_eq!(child.wait().unwrap().signal(), Some(6));
            assert_eq!(f.root.join("sent").exists(), mode == "after");
            assert!(matches!(
                f.run(Some(&f.store), None, false, None, 0.01).0,
                Err(Error::ResultUnknown { .. })
            ));
            assert_eq!(f.requests(), 0);
        }
        close(f.money(), 0.01);
    }
}

#[test]
fn atomic_state_write_matrix() {
    use FaultPoint::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    for identity in [
        flash_identity(Region::Beijing),
        long_identity(Region::Beijing),
    ] {
        let is_long = identity.max_piece.is_none();
        let stages = if is_long {
            vec![Upload, Paid, Task, Billed, Answered, Settled]
        } else {
            vec![Paid, Answered, Settled]
        };
        for stage in stages {
            for point in [
                Write("state.json"),
                Rename("state.json"),
                Sync("state.json"),
            ] {
                let f = Fixture::new(identity.clone(), echo(), 1);
                let armed = AtomicBool::new(false);
                let fault = f.store.clone().with_fault(move |p| {
                    if p == stage {
                        armed.store(true, Ordering::Relaxed);
                    }
                    if p == point && armed.load(Ordering::Relaxed) {
                        return Err(Error::Internal("强退".into()));
                    }
                    Ok(())
                });
                assert!(f.run(Some(&fault), None, false, None, 0.01).0.is_err());
                drop(fault);
                let durable = point == Sync("state.json");
                let unknown = stage == Paid && durable || stage == Task && !durable;
                let sent = matches!(stage, Task | Billed | Answered | Settled);
                assert_eq!(f.requests(), usize::from(sent), "{stage:?} {point:?}");
                close(f.money(), if sent { 0.01 } else { 0.0 });
                let out = f.run(Some(&f.store), None, false, None, 0.01).0;
                if unknown {
                    assert!(
                        matches!(out, Err(Error::ResultUnknown { .. })),
                        "{stage:?} {point:?}: {out:?}"
                    );
                    assert_eq!(f.requests(), usize::from(sent));
                } else {
                    assert!(!done(out).segments.is_empty());
                    assert_eq!(f.requests(), 1);
                    close(f.money(), 0.01);
                }
            }
        }
    }
}

#[test]
fn answered_delta_recovery_and_purge() {
    use serde_json::json;
    for clear in [false, true] {
        let f = Fixture::new(
            openai_identity(),
            scripted([(
                Http::OpenAi,
                response(
                    200,
                    json!({
                        "text":"Hello.","usage":{"type":"duration","seconds":0.5}
                    }),
                ),
            )]),
            1,
        );
        let fault = f.store.clone().with_fault(|p| {
            if p == FaultPoint::Finish {
                Err(Error::Internal("强退".into()))
            } else {
                Ok(())
            }
        });
        let (out, spent) = f.run(Some(&fault), None, false, None, 0.01);
        assert!(out.is_err());
        close(spent.usd, 0.01);
        close(f.money(), 0.01);
        close(f.quote(None, false, None).unwrap().usd, 0.0);
        if clear {
            assert_eq!(f.store.clear(None, true).unwrap()[0].cleared.removed, 1);
        } else {
            let (out, spent) = f.run(Some(&f.store), None, false, None, 0.0);
            done(out);
            close(spent.usd, -0.005);
            assert!(!spent.estimated);
        }
        close(f.money(), 0.005);
        assert_eq!(f.requests(), 1);
    }
}

#[test]
fn source_changes_after_result_still_commits() {
    let mut fixture = Fixture::new(flash_identity(Region::Beijing), echo(), 1);
    let source = fixture.source.clone();
    fixture.cloud = scripted([(
        Http::Flash,
        Reply::Hook(Arc::new(move || {
            fs::write(&source, b"changed source").unwrap()
        })),
    )]);
    assert!(matches!(
        fixture.run(Some(&fixture.store), None, false, None, 0.01).0,
        Err(Error::Changed)
    ));
    close(fixture.money(), 0.01);
    let value: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.state_path()).unwrap()).unwrap();
    assert_eq!(value["pieces"], 1);
    assert_eq!(fixture.requests(), 1);
}

#[test]
fn ledger_off_preflight_and_usage() {
    for identity in [
        flash_identity(Region::Beijing),
        long_identity(Region::Beijing),
    ] {
        let mut f = Fixture::new(identity.clone(), echo(), 1);
        let (out, spent) = f.run(None, None, false, None, 0.01);
        let transcript = done(out);
        assert!(transcript.id.is_empty());
        close(spent.usd, 0.01);
        close(f.money(), 0.0);
        assert!(f.store.list().unwrap().is_empty());

        if identity.max_piece.is_none() {
            f.plan = plan::long_file(Origin::ZERO, [0, 7201 * u64::from(RATE)]);
        } else {
            f.plan.pieces = vec![f.plan.pieces[0].clone(); 80];
        }
        let result = job::quote(
            &f.job(None, None, false),
            &mut |_| Ok(f.plan.clone()),
            &identity,
            &f.rate(),
            None,
        );
        assert!(matches!(result, Err(Error::TooLarge(_))));
    }
}

#[test]
fn denied_redo_preserves_unknown() {
    use engine_audio::cloud::transport::Fault;
    for damage in [false, true] {
        let f = Fixture::new(
            openai_identity(),
            scripted([(Http::OpenAi, Reply::Unknown(Fault::Timeout))]),
            1,
        );
        let Err(Error::ResultUnknown { id, .. }) = f.run(Some(&f.store), None, false, None, 0.01).0
        else {
            panic!()
        };
        if damage {
            edit_state(&f, |v| v["merge_version"] = 0.into());
        }
        assert!(matches!(
            f.run(Some(&f.store), None, false, Some(&id), 0.0).0,
            Err(Error::Denied(_))
        ));
        assert!(matches!(
            f.run(Some(&f.store), None, false, None, 0.01).0,
            Err(Error::ResultUnknown { .. })
        ));
        assert_eq!(f.requests(), 1);
    }
}

#[test]
fn changed_during_upload_discards_address() {
    let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
    let source = f.source.clone();
    f.cloud = scripted([(
        Http::Upload,
        Reply::Hook(Arc::new(move || fs::write(&source, b"changed").unwrap())),
    )]);
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Err(Error::Changed)
    ));
    let value: serde_json::Value =
        serde_json::from_slice(&fs::read(f.state_path()).unwrap()).unwrap();
    assert!(value["cloud"]["upload"].is_null());
    fs::write(&f.source, b"source").unwrap();
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Upload), 2);
}

#[test]
fn migrated_cursor_is_stale() {
    let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
    let clock = f.clock.clone();
    f.cloud = scripted([(
        Http::Poll,
        Reply::Hook(Arc::new(move || clock.advance(Duration::from_secs(470)))),
    )]);
    let Outcome::Partial { next, .. } = f.run(Some(&f.store), None, false, None, 0.01).0.unwrap()
    else {
        panic!()
    };
    edit_state(&f, |v| v["merge_version"] = 0.into());
    done(f.run(Some(&f.store), Some(&next.after), false, None, 0.0).0);
    assert!(!f.state_path().exists());
    assert!(matches!(
        f.quote(Some(&next.after), false, None),
        Err(Error::StaleCursor)
    ));
}

#[test]
fn retry_after_does_not_poll_before_service_delay() {
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Poll,
            Reply::Reply(429, b"{}".to_vec(), Some(Duration::from_secs(120))),
        )]),
        1,
    );
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert!(f.clock.now() >= Duration::from_secs(120));
}

#[test]
fn changed_before_upload_never_sends() {
    let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
    f.change_on_open = true;
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Err(Error::Changed)
    ));
    assert_eq!(f.cloud.count(Http::Upload), 0);
}

#[test]
fn malformed_task_status_preserves_estimate() {
    use serde_json::json;
    for status in [None, Some("FUTURE")] {
        let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
        let clock = f.clock.clone();
        let mut result = json!({"transcription_url":"https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/r.json"});
        if let Some(status) = status {
            result["subtask_status"] = json!(status);
        }
        f.cloud = scripted([(
            Http::Poll,
            Reply::HookThen(
                Arc::new(move || clock.advance(Duration::from_secs(470))),
                Box::new(response(
                    200,
                    json!({"output":{"task_status":"SUCCEEDED","results":[result]}}),
                )),
            ),
        )]);
        let err = f
            .run(Some(&f.store), None, false, None, 0.01)
            .0
            .unwrap_err();
        assert_eq!(err.kind(), "service");
        assert!(err.retry());
        assert!(err.to_string().contains("任务结果读不懂"));
        close(f.money(), 0.01);
        close(f.quote(None, false, None).unwrap().usd, 0.0);
        done(f.run(Some(&f.store), None, false, None, 0.0).0);
        assert_eq!(f.requests(), 1);
    }
}

#[test]
fn pending_task_settles_at_original_rate() {
    let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
    let clock = f.clock.clone();
    f.cloud = scripted([(
        Http::Poll,
        Reply::Hook(Arc::new(move || clock.advance(Duration::from_secs(470)))),
    )]);
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Ok(Outcome::Partial { .. })
    ));
    f.price = 1.0;
    let (out, usage) = f.run(Some(&f.store), None, false, None, 0.0);
    done(out);
    close(f.money(), 0.01);
    close(usage.usd, 0.0);
}

#[test]
fn zero_price_counts_actual_units_once() {
    let mut f = Fixture::new(openai_identity(), echo(), 1);
    f.price = 0.0;
    for store in [Some(&f.store), None] {
        let (out, spent) = f.run(store, None, true, None, 0.0);
        done(out);
        close(spent.units, 1.0);
        close(spent.usd, 0.0);
    }
}

#[test]
fn retry_after_exceeds_remaining_budget() {
    for route in [Http::Upload, Http::Poll] {
        let f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([(
                route,
                Reply::Reply(429, b"{}".to_vec(), Some(Duration::from_secs(600))),
            )]),
            1,
        );
        let (out, _) = f.run(Some(&f.store), None, false, None, 0.01);
        if route == Http::Upload {
            assert!(matches!(out, Err(Error::Timeout(_))));
            assert_eq!(f.requests(), 0);
        } else {
            assert!(matches!(out, Ok(Outcome::Partial { .. })));
            assert_eq!(f.requests(), 1);
        }
        assert_eq!(f.cloud.count(route), 1);
    }
}

#[test]
fn unknown_reason_and_second_rounding() {
    use engine_audio::cloud::transport::Fault;
    let mut f = Fixture::new(
        openai_identity(),
        scripted([(Http::OpenAi, Reply::Unknown(Fault::Timeout))]),
        1,
    );
    f.plan.range[1] = 100;
    f.plan.pieces[0].frames[1] = 100;
    f.plan.pieces[0].speech = vec![[0, 100]];
    let err = f
        .run(Some(&f.store), None, false, None, 0.01)
        .0
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("00:00–00:01 这一段的转写结果不明：等待云端响应超时")
    );
    let later = f
        .run(Some(&f.store), None, false, None, 0.01)
        .0
        .unwrap_err();
    assert!(
        later
            .to_string()
            .contains("00:00–00:01 这一段的转写结果不明（编号")
    );
}

#[test]
fn paid_timeout_is_recomputed_for_retry() {
    use engine_audio::cloud::transport::Fault;
    let mut f = Fixture::new(openai_identity(), echo(), 1);
    let clock = f.clock.clone();
    f.cloud = scripted([(
        Http::OpenAi,
        Reply::HookThen(
            Arc::new(move || clock.advance(Duration::from_secs(330))),
            Box::new(Reply::NotSent(Fault::Network)),
        ),
    )]);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    let times: Vec<_> = f
        .cloud
        .requests()
        .iter()
        .filter(|r| r.route == Http::OpenAi)
        .map(|r| r.timeout)
        .collect();
    assert_eq!(
        times,
        vec![Duration::from_secs(180), Duration::from_secs(139)]
    );
}

#[test]
fn redo_is_consumed_only_after_request_was_sent() {
    use engine_audio::cloud::transport::Fault;
    for sent in [false, true] {
        for damaged in [false, true] {
            let f = Fixture::new(
                openai_identity(),
                scripted([
                    (Http::OpenAi, Reply::Unknown(Fault::Timeout)),
                    (
                        Http::OpenAi,
                        if sent {
                            response(401, serde_json::json!({}))
                        } else {
                            Reply::NotSent(Fault::Invalid)
                        },
                    ),
                ]),
                1,
            );
            let Err(Error::ResultUnknown { id, .. }) =
                f.run(Some(&f.store), None, false, None, 0.01).0
            else {
                panic!()
            };
            if damaged {
                edit_state(&f, |v| v["merge_version"] = 0.into());
            }
            assert!(
                f.run(Some(&f.store), None, false, Some(&id), 0.01)
                    .0
                    .is_err()
            );
            let quote = f.quote(None, false, None);
            assert_eq!(quote.is_ok(), sent);
            if !sent {
                assert!(matches!(quote, Err(Error::ResultUnknown { id: old, .. }) if old == id));
            }
        }
    }
}

#[test]
fn interrupted_migration_removes_old_version_on_resume() {
    let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 1);
    let clock = f.clock.clone();
    f.cloud = scripted([(
        Http::Poll,
        Reply::Hook(Arc::new(move || clock.advance(Duration::from_secs(470)))),
    )]);
    let Outcome::Partial { next, .. } = f.run(Some(&f.store), None, false, None, 0.01).0.unwrap()
    else {
        panic!()
    };
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let interrupted = f.store.clone().with_fault(|p| {
        if p == FaultPoint::Remove {
            Err(Error::Internal("强退".into()))
        } else {
            Ok(())
        }
    });
    assert!(
        f.run(Some(&interrupted), Some(&next.after), false, None, 0.0)
            .0
            .is_err()
    );
    assert!(f.state_path().exists());
    done(f.run(Some(&f.store), None, false, None, 0.0).0);
    assert!(!f.state_path().exists());
    assert!(matches!(
        f.quote(Some(&next.after), false, None),
        Err(Error::StaleCursor)
    ));
    assert_eq!(f.requests(), 1);
}

#[test]
fn redo_rollback_on_ledger_or_hold_failure() {
    use engine_audio::cloud::transport::Fault;
    for point in [FaultPoint::Begin, FaultPoint::Settle] {
        for damaged in [false, true] {
            let f = Fixture::new(
                openai_identity(),
                scripted([(Http::OpenAi, Reply::Unknown(Fault::Timeout))]),
                1,
            );
            let Err(Error::ResultUnknown { id, .. }) =
                f.run(Some(&f.store), None, false, None, 0.01).0
            else {
                panic!()
            };
            if damaged {
                edit_state(&f, |v| v["merge_version"] = 0.into());
            }
            let ledger_path = f.ledger.book("audio", "openai").path().unwrap().to_owned();
            let path = if point == FaultPoint::Begin {
                ledger_path
            } else {
                ledger_path.with_file_name("openai-holds.jsonl")
            };
            let saved = path.with_extension("backup");
            let blocked_path = path.clone();
            let backup_path = saved.clone();
            let blocked = f.store.clone().with_fault(move |p| {
                if p == point {
                    fs::rename(&blocked_path, &backup_path).unwrap();
                    fs::create_dir(&blocked_path).unwrap();
                }
                Ok(())
            });
            assert!(
                f.run(Some(&blocked), None, false, Some(&id), 0.01)
                    .0
                    .is_err()
            );
            fs::remove_dir(&path).unwrap();
            fs::rename(&saved, &path).unwrap();
            assert!(
                matches!(f.quote(None, false, None), Err(Error::ResultUnknown { id: old, .. }) if old == id)
            );
            assert_eq!(f.requests(), 1);
        }
    }
}

fn openai_seconds(seconds: f64) -> Reply {
    response(
        200,
        serde_json::json!({"text":"Hello.","usage":{"type":"duration","seconds":seconds}}),
    )
}
/// 把文件换成同名文件夹：之后读写它都出错。交回复原的函数。
fn block(path: PathBuf) -> impl Fn() {
    let saved = path.with_extension("backup");
    fs::rename(&path, &saved).unwrap();
    fs::create_dir(&path).unwrap();
    move || {
        fs::remove_dir(&path).unwrap();
        fs::rename(&saved, &path).unwrap();
    }
}

#[test]
fn redo_waits_for_the_request_that_covers_its_range() {
    use engine_audio::cloud::transport::Fault;
    // 换了计划从头重转，第一片被拒：第二片那笔不明的还在，仍要编号。
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([
            (Http::Flash, Reply::Echo),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
            (Http::Flash, response(401, serde_json::json!({}))),
        ]),
        2,
    );
    let Err(Error::ResultUnknown { id, start_ms, .. }) =
        f.run(Some(&f.store), None, false, None, 0.02).0
    else {
        panic!()
    };
    assert_eq!(start_ms, 1000);
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let (out, _) = f.run(Some(&f.store), None, false, Some(&id), 0.02);
    assert_eq!(out.unwrap_err().kind(), "auth");
    assert_eq!(f.requests(), 3);
    for result in [
        f.quote(None, true, None).map(|_| ()),
        f.run(Some(&f.store), None, true, None, 0.02).0.map(|_| ()),
    ] {
        assert!(matches!(result, Err(Error::ResultUnknown { id: old, .. }) if old == id));
    }
    assert_eq!(f.requests(), 3);
    done(f.run(Some(&f.store), None, false, Some(&id), 0.02).0);
    assert_eq!(f.requests(), 5);
    close(f.money(), 0.04);
    // 旧版那一片已经付过钱的文字还在。
    assert!(
        fs::metadata(f.state_path().with_file_name("pieces.jsonl"))
            .unwrap()
            .len()
            > 0
    );
}

#[test]
fn two_unknown_requests_are_redone_one_by_one() {
    use engine_audio::cloud::transport::Fault;
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([
            (Http::Flash, Reply::Echo),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
        ]),
        2,
    );
    let unknown = |out: Result<Outcome, Error>| match out {
        Err(Error::ResultUnknown { id, start_ms, .. }) => (id, start_ms),
        other => panic!("{other:?}"),
    };
    let run = |redo: Option<&str>| f.run(Some(&f.store), None, false, redo, 0.02).0;
    let (second, at) = unknown(run(None));
    assert_eq!(at, 1000);
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let (first, at) = unknown(run(Some(&second)));
    assert_eq!(at, 0);
    assert_eq!(f.requests(), 3);
    // 先要最前面那笔的编号；给了别的一个请求都不发。
    assert_eq!(unknown(run(Some(&second))).0, first);
    assert_eq!(f.requests(), 3);
    assert_eq!(unknown(run(Some(&first))).0, second);
    assert_eq!(f.requests(), 4);
    done(run(Some(&second)));
    assert_eq!(f.requests(), 5);
    close(f.money(), 0.05);
}

#[test]
fn rejected_request_is_revoked_even_when_the_ledger_fails() {
    use std::sync::Mutex;
    let mut f = Fixture::new(openai_identity(), echo(), 1);
    let ledger = f.ledger.book("audio", "openai").path().unwrap().to_owned();
    let restore = Arc::new(Mutex::new(None));
    let slot = restore.clone();
    f.cloud = scripted([(
        Http::OpenAi,
        Reply::HookThen(
            Arc::new(move || *slot.lock().unwrap() = Some(block(ledger.clone()))),
            Box::new(response(401, serde_json::json!({}))),
        ),
    )]);
    assert!(f.run(Some(&f.store), None, false, None, 0.01).0.is_err());
    restore.lock().unwrap().take().unwrap()();
    close(f.money(), 0.01);
    close(f.quote(None, false, None).unwrap().usd, 0.01);
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
    done(out);
    assert_eq!(f.requests(), 2);
    close(f.money(), 0.01);
    close(spent.usd, 0.0);

    // 撤了账、还没从状态里拿掉就被强杀：不是「结果不明」。
    let f = Fixture::new(
        openai_identity(),
        scripted([(Http::OpenAi, response(401, serde_json::json!({})))]),
        1,
    );
    let fault = f.store.clone().with_fault(|p| {
        if p == FaultPoint::Settled {
            Err(Error::Internal("强退".into()))
        } else {
            Ok(())
        }
    });
    assert!(f.run(Some(&fault), None, false, None, 0.01).0.is_err());
    close(f.money(), 0.0);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    close(f.money(), 0.01);
}

#[test]
fn spending_past_the_quote_stops_before_the_next_request() {
    let f = Fixture::new(
        openai_identity(),
        scripted([(Http::OpenAi, openai_seconds(2.0))]),
        2,
    );
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
    assert!(matches!(out, Err(Error::Denied(_))), "{out:?}");
    assert_eq!(f.requests(), 1);
    close(spent.usd, 0.02);
    close(f.quote(None, false, None).unwrap().usd, 0.01);
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    close(f.money(), 0.03);
    // 多出一点零头，或不到报价的 5%，照做。
    for (pieces, seconds) in [(3, 1.2), (30, 2.0)] {
        let f = Fixture::new(
            openai_identity(),
            scripted([(Http::OpenAi, openai_seconds(seconds))]),
            pieces,
        );
        let quote = f.quote(None, false, None).unwrap().usd;
        let (out, spent) = f.run(Some(&f.store), None, false, None, quote);
        done(out);
        assert_eq!(f.requests(), pieces);
        close(spent.usd, quote + (seconds - 1.0) * 0.01);
        close(f.money(), spent.usd);
    }
}

#[test]
fn deadline_covers_encoding() {
    for (identity, encode, sent) in [
        (openai_identity(), 385, false),
        (flash_identity(Region::Beijing), 385, false),
        (openai_identity(), 370, true),
    ] {
        let mut f = Fixture::new(identity, echo(), 1);
        let clock = f.clock.clone();
        f.cloud = Arc::new(
            FakeCloud::scripted([])
                .with_fake_encoding()
                .with_encode_hook(move || clock.advance(Duration::from_secs(encode))),
        );
        let (out, _) = f.run(Some(&f.store), None, false, None, 0.01);
        assert_eq!(f.requests(), usize::from(sent));
        if sent {
            done(out);
            assert_eq!(f.cloud.requests()[0].timeout, Duration::from_secs(100));
        } else {
            assert_eq!(out.unwrap_err().kind(), "timeout");
            close(f.money(), 0.0);
            close(f.quote(None, false, None).unwrap().usd, 0.01);
        }
    }
}

#[test]
fn throttled_download_waits_instead_of_polling_again() {
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(
            Http::Fetch,
            Reply::Reply(429, b"{}".to_vec(), Some(Duration::from_secs(120))),
        )]),
        1,
    );
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert!(f.clock.now() >= Duration::from_secs(120));
    assert_eq!(f.cloud.count(Http::Fetch), 2);
    // 模拟服务查第二次才成功，之后不再查。
    assert_eq!(f.cloud.count(Http::Poll), 2);

    let zero = || Reply::Reply(429, b"{}".to_vec(), Some(Duration::ZERO));
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([
            (Http::Poll, zero()),
            (Http::Poll, zero()),
            (Http::Poll, zero()),
            (Http::Fetch, zero()),
            (Http::Fetch, zero()),
        ]),
        1,
    );
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert!(f.clock.now() >= Duration::from_secs(12));
}

#[test]
fn zero_price_usage_is_reported_once_after_a_crash() {
    let mut f = Fixture::new(openai_identity(), echo(), 1);
    f.price = 0.0;
    let fault = f.store.clone().with_fault(|p| {
        if p == FaultPoint::Settled {
            Err(Error::Internal("强退".into()))
        } else {
            Ok(())
        }
    });
    let (out, spent) = f.run(Some(&fault), None, false, None, 0.0);
    assert!(out.is_err());
    close(spent.units, 1.0);
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.0);
    done(out);
    close(spent.units, 0.0);
    assert_eq!(f.requests(), 1);
}

#[test]
fn interrupted_move_of_an_unknown_request_still_needs_its_id() {
    use engine_audio::cloud::transport::Fault;
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(Http::Flash, Reply::Unknown(Fault::Timeout))]),
        1,
    );
    let Err(Error::ResultUnknown { id, .. }) = f.run(Some(&f.store), None, false, None, 0.01).0
    else {
        panic!()
    };
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let interrupted = f.store.clone().with_fault(|p| {
        if p == FaultPoint::Remove {
            Err(Error::Internal("强退".into()))
        } else {
            Ok(())
        }
    });
    assert!(
        f.run(Some(&interrupted), None, false, Some(&id), 0.01)
            .0
            .is_err()
    );
    assert!(f.state_path().exists());
    assert!(matches!(
        f.run(Some(&f.store), None, false, None, 0.01).0,
        Err(Error::ResultUnknown { id: old, .. }) if old == id
    ));
    assert!(!f.state_path().exists());
    assert_eq!(f.requests(), 1);
    done(f.run(Some(&f.store), None, false, Some(&id), 0.01).0);
    assert_eq!(f.requests(), 2);
    close(f.money(), 0.02);
}

#[test]
fn a_piece_covering_several_unknown_requests_needs_every_id() {
    use engine_audio::cloud::transport::Fault;
    let mut f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([
            (Http::Flash, Reply::Echo),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
        ]),
        2,
    );
    let unknown = |out: Result<Outcome, Error>| match out {
        Err(Error::ResultUnknown { id, start_ms, .. }) => (id, start_ms),
        other => panic!("{other:?}"),
    };
    let (second, _) = unknown(f.run(Some(&f.store), None, false, None, 0.02).0);
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let (first, _) = unknown(f.run(Some(&f.store), None, false, Some(&second), 0.02).0);
    // 再换一次计划：两片合成一片，两笔都盖住。
    let version_2 = f
        .state_path()
        .parent()
        .unwrap()
        .with_file_name(format!("{}-2", f.settings.fingerprint()))
        .join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&version_2).unwrap()).unwrap();
    state["merge_version"] = 0.into();
    fs::write(&version_2, state.to_string()).unwrap();
    let whole = [0, 2 * u64::from(RATE)];
    f.plan.pieces.truncate(1);
    f.plan.pieces[0].frames = whole;
    f.plan.pieces[0].speech = vec![whole];
    assert_eq!(f.requests(), 3);
    let (missing, at) = unknown(f.run(Some(&f.store), None, false, Some(&first), 0.02).0);
    assert_eq!((&missing, at), (&second, 1000));
    assert_eq!(f.requests(), 3);
    // 给过的那一笔记下了，不用再给；另一笔不给照样不发。
    assert_eq!(
        unknown(f.run(Some(&f.store), None, true, None, 0.02).0).0,
        second
    );
    assert_eq!(f.requests(), 3);
    done(f.run(Some(&f.store), None, false, Some(&second), 0.02).0);
    assert_eq!(f.requests(), 4);
    close(f.money(), 0.05);
}

#[test]
fn an_unknown_request_in_new_silence_does_not_block_the_next() {
    use engine_audio::cloud::transport::Fault;
    let mut f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([
            (Http::Flash, Reply::Echo),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
            (Http::Flash, Reply::Unknown(Fault::Timeout)),
        ]),
        2,
    );
    let unknown = |out: Result<Outcome, Error>| match out {
        Err(Error::ResultUnknown { id, .. }) => id,
        other => panic!("{other:?}"),
    };
    let second = unknown(f.run(Some(&f.store), None, false, None, 0.02).0);
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let first = unknown(f.run(Some(&f.store), None, false, Some(&second), 0.02).0);
    let version_2 = f
        .state_path()
        .parent()
        .unwrap()
        .with_file_name(format!("{}-2", f.settings.fingerprint()))
        .join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&version_2).unwrap()).unwrap();
    state["merge_version"] = 0.into();
    fs::write(&version_2, state.to_string()).unwrap();
    // 新计划把第一笔那一段当成静音。
    f.plan.pieces.remove(0);
    assert_eq!(
        unknown(f.run(Some(&f.store), None, false, Some(&first), 0.02).0),
        second
    );
    done(f.run(Some(&f.store), None, false, Some(&second), 0.02).0);
    assert_eq!(f.requests(), 4);
    f.quote(None, true, None).unwrap();
}

#[test]
fn an_expired_link_is_not_refreshed_at_once() {
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Fetch, response(403, serde_json::json!({})))]),
        1,
    );
    done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(f.cloud.count(Http::Fetch), 2);
    assert_eq!(f.cloud.count(Http::Poll), 3);
    // 第一次和第二次查之间、换链接之前各等至少 2 秒。
    assert!(
        f.clock.now() >= Duration::from_secs(4),
        "{:?}",
        f.clock.now()
    );
}

/// 到过 `stage` 以后，在 `point` 那一下强退。
fn broken_at(store: &Store, stage: FaultPoint, point: FaultPoint) -> Store {
    use std::sync::atomic::{AtomicBool, Ordering};
    let armed = AtomicBool::new(false);
    store.clone().with_fault(move |p| {
        if p == stage {
            armed.store(true, Ordering::Relaxed);
        }
        if p == point && armed.load(Ordering::Relaxed) {
            return Err(Error::Internal("强退".into()));
        }
        Ok(())
    })
}
const STATE_WRITES: [FaultPoint; 3] = [
    FaultPoint::Write("state.json"),
    FaultPoint::Rename("state.json"),
    FaultPoint::Sync("state.json"),
];

#[test]
fn rejection_write_matrix() {
    use FaultPoint::*;
    for identity in [
        flash_identity(Region::Beijing),
        long_identity(Region::Beijing),
    ] {
        let is_long = identity.max_piece.is_none();
        for stage in [Answered, Settled] {
            for point in STATE_WRITES.into_iter().chain([stage]) {
                let route = if is_long { Http::Submit } else { Http::Flash };
                let f = Fixture::new(
                    identity.clone(),
                    scripted([(route, response(401, serde_json::json!({})))]),
                    1,
                );
                let broken = broken_at(&f.store, stage, point);
                assert!(f.run(Some(&broken), None, false, None, 0.01).0.is_err());
                drop(broken);
                let case = format!("{stage:?} {point:?} {is_long}");
                let noted = stage == Settled || point == Sync("state.json");
                close(f.money(), if stage == Settled { 0.0 } else { 0.01 });
                let out = f.run(Some(&f.store), None, false, None, 0.01).0;
                if noted {
                    assert!(!done(out).segments.is_empty(), "{case}");
                    assert_eq!(f.requests(), 2, "{case}");
                    // 被拒的地址不再用
                    let uploads = if is_long { 2 } else { 0 };
                    assert_eq!(f.cloud.count(Http::Upload), uploads, "{case}");
                } else {
                    assert!(matches!(out, Err(Error::ResultUnknown { .. })), "{case}");
                    assert_eq!(f.requests(), 1, "{case}");
                }
                close(f.money(), 0.01);
            }
        }
    }
}

#[test]
fn migration_write_matrix() {
    use FaultPoint::*;
    use engine_audio::cloud::transport::Fault;
    for task in [true, false] {
        for point in [
            Mkdir,
            Counter,
            Write("plan.json"),
            Rename("plan.json"),
            Sync("plan.json"),
            Write("state.json"),
            Rename("state.json"),
            Sync("state.json"),
            Remove,
        ] {
            let identity = if task {
                long_identity(Region::Beijing)
            } else {
                flash_identity(Region::Beijing)
            };
            let mut f = Fixture::new(identity, echo(), 1);
            let clock = f.clock.clone();
            f.cloud = if task {
                scripted([(
                    Http::Poll,
                    Reply::Hook(Arc::new(move || clock.advance(Duration::from_secs(470)))),
                )])
            } else {
                scripted([(Http::Flash, Reply::Unknown(Fault::Timeout))])
            };
            let first = f.run(Some(&f.store), None, false, None, 0.01).0;
            let redo = match first {
                Err(Error::ResultUnknown { id, .. }) => Some(id),
                Ok(Outcome::Partial { .. }) => None,
                other => panic!("{other:?}"),
            };
            edit_state(&f, |v| v["merge_version"] = 0.into());
            let broken = broken_at(&f.store, point, point);
            let quoted = if task { 0.0 } else { 0.01 };
            let out = f.run(Some(&broken), None, false, redo.as_deref(), quoted).0;
            assert!(out.is_err(), "{task} {point:?}: {out:?}");
            drop(broken);
            assert_eq!(f.requests(), 1, "{task} {point:?}");
            close(f.money(), 0.01);
            if !task {
                // 搬到一半也还要那个编号
                assert!(
                    matches!(f.run(Some(&f.store), None, true, None, 0.01).0, Err(Error::ResultUnknown { id, .. }) if Some(&id) == redo.as_ref()),
                    "{point:?}"
                );
            }
            done(
                f.run(Some(&f.store), None, false, redo.as_deref(), quoted)
                    .0,
            );
            assert!(!f.state_path().exists());
            assert_eq!(f.requests(), if task { 1 } else { 2 });
            assert_eq!(f.cloud.count(Http::Upload), usize::from(task));
            close(f.money(), if task { 0.01 } else { 0.02 });
        }
    }
}

#[test]
fn late_settlement_write_matrix() {
    for identity in [openai_identity(), long_identity(Region::Beijing)] {
        for point in STATE_WRITES {
            let f = Fixture::new(identity.clone(), echo(), 1);
            // 结果提交了，没来得及结清
            let first = broken_at(&f.store, FaultPoint::Finish, FaultPoint::Finish);
            assert!(f.run(Some(&first), None, false, None, 0.01).0.is_err());
            // 补结完、改状态时又断
            let second = broken_at(&f.store, point, point);
            assert!(f.run(Some(&second), None, false, None, 0.0).0.is_err());
            drop((first, second));
            done(f.run(Some(&f.store), None, false, None, 0.0).0);
            assert_eq!(f.requests(), 1, "{point:?}");
            close(f.money(), 0.01);
        }
    }
}

fn succeeded() -> Reply {
    response(
        200,
        serde_json::json!({"output":{"task_status":"SUCCEEDED","results":[{"subtask_status":"SUCCEEDED","transcription_url":"https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/fake/result.json"}]},"usage":{"duration":1}}),
    )
}

#[test]
fn a_paid_task_whose_result_is_gone_waits_for_consent() {
    // 链接失效、任务也查不到了；第二次查在同一次调用里，或隔一次调用。
    for later in [false, true] {
        for gone in [
            response(404, serde_json::json!({})),
            response(200, serde_json::json!({"output":{"task_status":"UNKNOWN"}})),
        ] {
            let expired = || (Http::Fetch, response(403, serde_json::json!({})));
            let mut steps = vec![(Http::Poll, succeeded()), expired()];
            if later {
                steps.extend([(Http::Poll, succeeded()), expired()]);
            }
            steps.push((Http::Poll, gone));
            let f = Fixture::new(long_identity(Region::Beijing), scripted(steps), 2);
            if later {
                let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
                assert!(out.unwrap_err().retry());
                // 还没取到稿，用量已经结清：实际 1 秒，估的是 2 秒
                close(spent.usd, 0.01);
                assert!(!spent.estimated);
                close(f.money(), 0.01);
                close(f.quote(None, false, None).unwrap().usd, 0.0);
                assert_eq!(f.store.clear(None, true).unwrap()[0].cleared.kept, 1);
            }
            let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
            let err = out.unwrap_err();
            let Error::ResultUnknown { id, charged, .. } = &err else {
                panic!("{err:?}")
            };
            assert!(*charged && !err.retry());
            assert!(err.to_string().contains("已付费"), "{err}");
            assert!(err.hint().contains(id));
            close(spent.usd, if later { 0.0 } else { 0.01 });
            close(f.money(), 0.01);

            // 再调不重发，也不再查
            let polls = f.cloud.count(Http::Poll);
            for fresh in [false, true] {
                for err in [
                    f.quote(None, fresh, None).unwrap_err(),
                    f.run(Some(&f.store), None, fresh, None, 0.02)
                        .0
                        .unwrap_err(),
                ] {
                    assert!(matches!(err, Error::ResultUnknown { charged: true, .. }));
                }
            }
            assert_eq!((f.requests(), f.cloud.count(Http::Poll)), (1, polls));
            assert_eq!(f.store.clear(None, true).unwrap()[0].cleared.kept, 1);
            close(f.money(), 0.01);

            close(f.quote(None, false, Some(id)).unwrap().usd, 0.02);
            done(f.run(Some(&f.store), None, false, Some(id), 0.02).0);
            assert_eq!(f.requests(), 2);
            close(f.money(), 0.03);
        }
    }
}

#[test]
fn a_paid_task_without_a_store_is_settled_once() {
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([
            (Http::Poll, succeeded()),
            (Http::Fetch, response(403, serde_json::json!({}))),
            (Http::Poll, response(404, serde_json::json!({}))),
        ]),
        2,
    );
    let (out, spent) = f.run(None, None, false, None, 0.02);
    assert!(matches!(
        out,
        Err(Error::ResultUnknownNoStore { charged: true, .. })
    ));
    close(spent.usd, 0.01);
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Poll, succeeded())]),
        2,
    );
    let (out, spent) = f.run(None, None, false, None, 0.02);
    done(out);
    close(spent.usd, 0.01);
}

#[test]
fn answered_text_on_disk_is_taken_back_after_a_crash() {
    let paid = || {
        response(
            200,
            serde_json::json!({"text":"paid words","usage":{"seconds":0.5}}),
        )
    };
    for damage in ["none", "forget", "torn", "other", "old"] {
        let f = Fixture::new(
            openai_identity(),
            scripted([(Http::OpenAi, Reply::Echo), (Http::OpenAi, paid())]),
            3,
        );
        // 第二片写完、还没记进状态时强退
        let seen = std::sync::atomic::AtomicUsize::new(0);
        let interrupted = f.store.clone().with_fault(move |p| {
            if p == FaultPoint::Answered
                && seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1
            {
                Err(Error::Internal("强退".into()))
            } else {
                Ok(())
            }
        });
        assert!(
            f.run(Some(&interrupted), None, false, None, 0.03)
                .0
                .is_err()
        );
        close(f.money(), 0.02);
        let path = f.state_path().with_file_name("pieces.jsonl");
        let text = fs::read_to_string(&path).unwrap();
        let (kept, tail) = text.trim_end().rsplit_once('\n').unwrap();
        assert!(tail.contains("paid words"));
        let mut line: serde_json::Value = serde_json::from_str(tail).unwrap();
        match damage {
            "torn" => fs::write(&path, text.trim_end()).unwrap(),
            "other" => line["request"] = "0123456789abcdef".into(),
            "old" => {
                line.as_object_mut().unwrap().remove("request");
                line.as_object_mut().unwrap().remove("piece");
            }
            _ => {}
        }
        if matches!(damage, "other" | "old") {
            fs::write(&path, format!("{kept}\n{line}\n")).unwrap();
        }
        match damage {
            "none" => {
                // 报价只看不写
                let before = fs::read(f.state_path()).unwrap();
                close(f.quote(None, false, None).unwrap().usd, 0.01);
                assert_eq!(fs::read(f.state_path()).unwrap(), before);
                let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
                let all = done(out);
                assert_eq!(all.segments[1].text, "paid words");
                assert_eq!(all.segments.len(), 3);
                close(spent.usd, 0.005);
                close(f.money(), 0.025);
                assert_eq!(f.requests(), 3);
            }
            "forget" => {
                assert_eq!(f.store.forget(&f.settings.recording).unwrap().removed, 1);
                close(f.money(), 0.015);
            }
            _ => {
                let Err(Error::ResultUnknown { id, charged, .. }) =
                    f.run(Some(&f.store), None, false, None, 0.02).0
                else {
                    panic!("{damage}")
                };
                assert!(!charged);
                assert_eq!(f.requests(), 2, "{damage}");
                done(f.run(Some(&f.store), None, false, Some(&id), 0.02).0);
                assert_eq!(f.requests(), 4, "{damage}");
                close(f.money(), 0.04);
            }
        }
    }
}

#[test]
fn taking_back_answered_text_survives_another_crash() {
    for identity in [openai_identity(), long_identity(Region::Beijing)] {
        for point in STATE_WRITES {
            let f = Fixture::new(identity.clone(), echo(), 1);
            let first = broken_at(&f.store, FaultPoint::Answered, FaultPoint::Answered);
            assert!(f.run(Some(&first), None, false, None, 0.01).0.is_err());
            let second = broken_at(&f.store, point, point);
            assert!(f.run(Some(&second), None, false, None, 0.0).0.is_err());
            drop((first, second));
            assert!(
                !done(f.run(Some(&f.store), None, false, None, 0.0).0)
                    .segments
                    .is_empty()
            );
            assert_eq!(f.requests(), 1, "{point:?}");
            close(f.money(), 0.01);
        }
    }
}

#[test]
fn lines_and_states_written_before_request_ids_still_resume() {
    let f = Fixture::new(openai_identity(), echo(), 2);
    let interrupted = broken_at(&f.store, FaultPoint::Settled, FaultPoint::Paid);
    assert!(
        f.run(Some(&interrupted), None, false, None, 0.02)
            .0
            .is_err()
    );
    let path = f.state_path().with_file_name("pieces.jsonl");
    let mut line: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for name in ["request", "piece"] {
        assert!(line.as_object_mut().unwrap().remove(name).is_some());
    }
    let line = format!("{line}\n");
    fs::write(&path, &line).unwrap();
    edit_state(&f, |v| {
        v["committed"] = line.len().into();
        assert!(v["cloud"].get("billed").is_none());
    });
    let (out, _) = f.run(Some(&f.store), None, false, None, 0.01);
    assert_eq!(done(out).segments.len(), 2);
    assert_eq!(f.requests(), 2);
    close(f.money(), 0.02);
}

#[test]
fn paid_text_is_kept_when_word_times_are_missing() {
    let f = Fixture::new(
        flash_identity(Region::Beijing),
        scripted([(
            Http::Flash,
            response(
                200,
                serde_json::json!({"output":{"text":"收到。","sentence":{"text":"收到。","begin_time":0,"end_time":1000,"words":[{"text":"收到","begin_time":0,"punctuation":"。"}]}},"usage":{"duration":1}}),
            ),
        )]),
        1,
    );
    let t = done(f.run(Some(&f.store), None, false, None, 0.01).0);
    assert_eq!(t.segments[0].text, "收到。");
}

#[test]
fn what_a_task_cost_moves_with_it_to_a_new_version() {
    let expired = || (Http::Fetch, response(403, serde_json::json!({})));
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([
            (Http::Poll, succeeded()),
            expired(),
            (Http::Poll, succeeded()),
            expired(),
            (Http::Poll, response(404, serde_json::json!({}))),
        ]),
        2,
    );
    assert!(f.run(Some(&f.store), None, false, None, 0.02).0.is_err());
    edit_state(&f, |v| v["merge_version"] = 0.into());
    let out = f.run(Some(&f.store), None, false, None, 0.0).0;
    assert!(
        matches!(out, Err(Error::ResultUnknown { charged: true, .. })),
        "{out:?}"
    );
    assert!(!f.state_path().exists());
    assert!(matches!(
        f.quote(None, true, None),
        Err(Error::ResultUnknown { charged: true, .. })
    ));
    assert_eq!(f.requests(), 1);
    close(f.money(), 0.01);
}

#[test]
fn a_task_that_vanished_before_it_was_seen_done_waits_for_consent() {
    for gone in [
        response(404, serde_json::json!({})),
        response(200, serde_json::json!({"output":{"task_status":"UNKNOWN"}})),
    ] {
        let f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([(Http::Poll, gone)]),
            1,
        );
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.01);
        let err = out.unwrap_err();
        let Error::ResultUnknown {
            id, charged: false, ..
        } = &err
        else {
            panic!("{err:?}")
        };
        assert!(err.to_string().contains("查不到") && !err.retry());
        close(spent.usd, 0.01);
        assert!(spent.estimated);
        for fresh in [false, true] {
            for err in [
                f.quote(None, fresh, None).unwrap_err(),
                f.run(Some(&f.store), None, fresh, None, 0.01)
                    .0
                    .unwrap_err(),
            ] {
                assert!(matches!(err, Error::ResultUnknown { charged: false, .. }));
            }
        }
        assert_eq!((f.requests(), f.cloud.count(Http::Poll)), (1, 1));
        // 估值不撤
        close(f.money(), 0.01);
        close(f.quote(None, false, Some(id)).unwrap().usd, 0.01);
        done(f.run(Some(&f.store), None, false, Some(id), 0.01).0);
        assert_eq!((f.requests(), f.cloud.count(Http::Upload)), (2, 2));
        close(f.money(), 0.02);
    }
}

#[test]
fn a_paid_task_without_a_link_keeps_what_it_cost() {
    let no_link = serde_json::json!({"output":{"task_status":"SUCCEEDED","results":[{"subtask_status":"SUCCEEDED"}]},"usage":{"duration":1}});
    for gone in [false, true] {
        let mut f = Fixture::new(long_identity(Region::Beijing), echo(), 2);
        let clock = f.clock.clone();
        let mut steps = vec![(
            Http::Poll,
            Reply::HookThen(
                Arc::new(move || clock.advance(Duration::from_secs(470))),
                Box::new(response(200, no_link.clone())),
            ),
        )];
        if gone {
            steps.push((Http::Poll, response(404, serde_json::json!({}))));
        }
        f.cloud = scripted(steps);
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
        let err = out.unwrap_err();
        assert_eq!((err.kind(), err.retry()), ("service", true));
        close(spent.usd, 0.01);
        close(f.money(), 0.01);
        close(f.quote(None, false, None).unwrap().usd, 0.0);
        let out = f.run(Some(&f.store), None, false, None, 0.0).0;
        if gone {
            assert!(matches!(
                out,
                Err(Error::ResultUnknown { charged: true, .. })
            ));
        } else {
            done(out);
        }
        assert_eq!(f.requests(), 1);
        close(f.money(), 0.01);
    }
}

#[test]
fn an_estimated_cost_waits_for_the_reported_one() {
    // 成功了却没报用量：先不结清，下一次报了准数才结；任务没了就照估的结。
    let unreported = |link: bool| {
        let mut result = serde_json::json!({"subtask_status":"SUCCEEDED"});
        if link {
            result["transcription_url"] =
                "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/fake/result.json".into();
        }
        response(
            200,
            serde_json::json!({"output":{"task_status":"SUCCEEDED","results":[result]}}),
        )
    };
    let expired = || (Http::Fetch, response(403, serde_json::json!({})));
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Poll, unreported(false)), (Http::Poll, succeeded())]),
        2,
    );
    let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
    done(out);
    close(spent.usd, 0.01);
    assert!(!spent.estimated);
    close(f.money(), 0.01);

    for (last, total) in [
        (succeeded(), 0.01),
        (response(404, serde_json::json!({})), 0.02),
    ] {
        let gone = total > 0.01;
        let f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([
                (Http::Poll, unreported(true)),
                expired(),
                (Http::Poll, unreported(true)),
                expired(),
                (Http::Poll, last),
            ]),
            2,
        );
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
        assert!(out.unwrap_err().retry());
        close(spent.usd, 0.02);
        assert!(spent.estimated);
        // 清理不动它，也不结清
        assert_eq!(f.store.clear(None, true).unwrap()[0].cleared.kept, 1);
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.0);
        if gone {
            assert!(matches!(
                out,
                Err(Error::ResultUnknown { charged: true, .. })
            ));
        } else {
            done(out);
        }
        close(spent.usd, total - 0.02);
        close(f.money(), total);
        assert_eq!(f.requests(), 1);
        assert_eq!(f.store.forget(&f.settings.recording).unwrap().removed, 1);
        close(f.money(), total);
    }
    let f = Fixture::new(
        long_identity(Region::Beijing),
        scripted([(Http::Poll, unreported(true)), expired()]),
        2,
    );
    let broken = broken_at(&f.store, FaultPoint::Append, FaultPoint::Append);
    assert!(f.run(Some(&broken), None, false, None, 0.02).0.is_err());
    assert_eq!(f.store.forget(&f.settings.recording).unwrap().removed, 1);
    close(f.money(), 0.02);
}

/// 估的是 2 秒 $0.02，准数是 1 秒、$0.005：时长和 token 分两次报，合起来才是。
const REPORTED: [&str; 2] = [
    r#"{"duration":1}"#,
    r#"{"input_tokens":3,"output_tokens":1}"#,
];
fn reported(usage: &str) -> Reply {
    let usage: serde_json::Value = serde_json::from_str(usage).unwrap();
    response(
        200,
        serde_json::json!({"output":{"task_status":"SUCCEEDED","results":[{"subtask_status":"SUCCEEDED","transcription_url":"https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/fake/result.json"}]},"usage":usage}),
    )
}
fn expired() -> (Http, Reply) {
    (Http::Fetch, response(403, serde_json::json!({})))
}
/// 每一项是一次查询，查到了却都取不回结果，最后一项除外；取不回两次就交回一次。
fn token_priced(polls: &[&str]) -> Fixture {
    let mut steps = vec![];
    for (i, usage) in polls.iter().enumerate() {
        steps.push((Http::Poll, reported(usage)));
        if i + 1 < polls.len() {
            steps.push(expired());
        }
    }
    let mut f = Fixture::new(long_identity(Region::Beijing), scripted(steps), 2);
    f.tokens = Some([0.001, 0.002]);
    f
}
fn settled_exactly_once(f: &Fixture) {
    let entries = f.ledger.book("audio", "bailian").entries(UNIX_EPOCH);
    close(entries.iter().map(|e| e.units).sum(), 1.0);
    close(f.money(), 0.005);
    assert!(!entries.last().unwrap().estimated);
    assert_eq!(f.requests(), 1);
}

#[test]
fn seconds_and_tokens_reported_apart_are_put_together() {
    let [seconds, tokens] = REPORTED;
    for (first, second) in [(seconds, tokens), (tokens, seconds)] {
        // 同一次调用里
        let f = token_priced(&[first, second]);
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
        done(out);
        close(spent.usd, 0.005);
        assert_eq!((spent.units, spent.estimated), (1.0, false));
        settled_exactly_once(&f);

        // 隔一次调用；准了以后再报的不改它
        let f = token_priced(&[first, first, second, r#"{"duration":9}"#, second]);
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.02);
        assert!(out.unwrap_err().retry());
        close(spent.usd, 0.02);
        assert!(spent.estimated);
        close(f.money(), 0.02);
        let (out, spent) = f.run(Some(&f.store), None, false, None, 0.0);
        assert!(out.unwrap_err().retry());
        close(spent.usd, -0.015);
        settled_exactly_once(&f);
        done(f.run(Some(&f.store), None, false, None, 0.0).0);
        settled_exactly_once(&f);
    }
}

#[test]
fn usage_reported_apart_survives_a_crash() {
    let [seconds, tokens] = REPORTED;
    for (first, second) in [(seconds, tokens), (tokens, seconds)] {
        for point in STATE_WRITES {
            // 第二次报的正在记，断了；再查时又只报了一样
            let f = token_priced(&[first, first, second, second]);
            assert!(f.run(Some(&f.store), None, false, None, 0.02).0.is_err());
            let broken = broken_at(&f.store, FaultPoint::Billed, point);
            assert!(f.run(Some(&broken), None, false, None, 0.0).0.is_err());
            drop(broken);
            close(f.money(), 0.02);
            done(f.run(Some(&f.store), None, false, None, 0.0).0);
            settled_exactly_once(&f);
        }
    }
}

#[test]
fn a_cost_written_by_1_7_0_takes_the_missing_half() {
    let [seconds, tokens] = REPORTED;
    let f = token_priced(&[seconds, seconds, tokens]);
    assert!(f.run(Some(&f.store), None, false, None, 0.02).0.is_err());
    // 那时只记用量，不记报过什么
    edit_state(&f, |v| {
        let paid = v["cloud"]["requests"][0].as_object_mut().unwrap();
        assert!(paid.remove("reported").is_some());
        assert_eq!(v["cloud"]["billed"].as_object().unwrap().len(), 1);
    });
    done(f.run(Some(&f.store), None, false, None, 0.0).0);
    settled_exactly_once(&f);
}

#[test]
fn sentences_missing_words_are_delivered_with_a_note() {
    let body = serde_json::json!({"transcripts":[{"text":"甲乙丙","sentences":[
        {"begin_time":0,"end_time":500,"text":"甲"},
        {"begin_time":550,"end_time":900,"text":""},
        {"begin_time":1000,"end_time":1300,"text":"丙"}]}]});
    // 不断、结果写完没记上、记上了没结清：头一次交回都要提醒，之后不提
    for crash in [None, Some(FaultPoint::Answered), Some(FaultPoint::Finish)] {
        let f = Fixture::new(
            long_identity(Region::Beijing),
            scripted([
                (Http::Poll, succeeded()),
                (Http::Fetch, response(200, body.clone())),
            ]),
            2,
        );
        if let Some(point) = crash {
            let broken = broken_at(&f.store, point, point);
            assert!(f.run(Some(&broken), None, false, None, 0.02).0.is_err());
        }
        for told in [true, false] {
            let out = f.run(Some(&f.store), None, false, None, 0.02).0.unwrap();
            let Outcome::Done {
                transcript, note, ..
            } = out
            else {
                panic!("{out:?}")
            };
            assert_eq!(transcript.segments.len(), 2);
            let noted = note.is_some_and(|n| n.contains("少字"));
            assert_eq!(noted, told, "{crash:?}");
        }
        assert_eq!((f.requests(), f.cloud.count(Http::Fetch)), (1, 1));
    }
}
