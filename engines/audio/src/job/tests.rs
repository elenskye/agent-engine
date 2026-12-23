use super::*;
use crate::{
    backend::{Raw, fake::Fake},
    pcm::Memory,
    store::tests::{plan, settings},
    time::Origin,
};

#[test]
fn partial_replays_and_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::write(&source, b"sample").unwrap();
    let store = Store::new(dir.path().join("store"));
    let clock = FakeClock::default();
    let pcm = vec![1; 48000];
    let mut backend = Fake::new(&clock, Duration::from_secs(200));
    let cancel = Cancel::new();
    let mut open = || Ok(Box::new(Memory::new(&pcm, Origin::ZERO)) as Box<dyn Pcm>);
    let mut scan = |_: &Settings| Ok(plan());
    let mut job = Job {
        store: Some(&store),
        settings: settings(),
        source: &source,
        fresh: false,
        after: None,
        deadline: Deadline::new(&clock, clock.now()),
        cancel: &cancel,
        progress: &|_, _| {},
    };
    let Outcome::Partial {
        next,
        segments,
        done_ms,
        total,
        ..
    } = run(&job, &mut open, &mut scan, &mut backend).unwrap()
    else {
        panic!("expected partial")
    };
    assert_eq!(done_ms, 2000);
    assert_eq!(total, segments.len() as u32);
    job.after = Some(&next.after);
    job.deadline = Deadline::new(&clock, clock.now());
    let Outcome::Done {
        transcript,
        from,
        cached: false,
        ..
    } = run(&job, &mut open, &mut scan, &mut backend).unwrap()
    else {
        panic!("expected done")
    };
    assert_eq!(segments, transcript.segments[..from]);
    let Outcome::Done {
        from: replay,
        cached: true,
        ..
    } = run(&job, &mut open, &mut scan, &mut backend).unwrap()
    else {
        panic!("expected cached")
    };
    assert_eq!(from, replay);
}

fn execute(
    store: Option<&Store>,
    source: &Path,
    settings: Settings,
    fresh: bool,
    after: Option<&str>,
    seconds: u64,
    p: Plan,
) -> Result<Outcome, Error> {
    let clock = FakeClock::default();
    let mut backend = Fake::new(&clock, Duration::from_secs(seconds));
    let cancel = Cancel::new();
    let pcm: Vec<i16> = (0..p.range[1]).map(|n| (n % 32749) as i16).collect();
    run(
        &Job {
            store,
            source,
            settings,
            fresh,
            after,
            deadline: Deadline::new(&clock, clock.now()),
            cancel: &cancel,
            progress: &|_, _| {},
        },
        &mut || Ok(Box::new(Memory::new(&pcm, p.origin))),
        &mut |_| Ok(p.clone()),
        &mut backend,
    )
}
fn completed(out: Outcome) -> Transcript {
    let Outcome::Done { transcript, .. } = out else {
        panic!("not done")
    };
    transcript
}

#[test]
fn every_write_fault_recovers_exact_segments() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    let reference = Store::new(root.path().join("ref")).with_fault(move |_| {
        observed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    });
    let expected = completed(
        execute(
            Some(&reference),
            &source,
            settings(),
            false,
            None,
            1,
            plan(),
        )
        .unwrap(),
    )
    .segments;
    for stop in 0..count.load(Ordering::Relaxed) {
        let base = Store::new(root.path().join(format!("fault-{stop}")));
        let observed = AtomicUsize::new(0);
        let failing = base.clone().with_fault(move |_| {
            if observed.fetch_add(1, Ordering::Relaxed) == stop {
                Err(Error::Internal("故障".into()))
            } else {
                Ok(())
            }
        });
        assert!(
            execute(Some(&failing), &source, settings(), false, None, 1, plan()).is_err(),
            "point {stop}"
        );
        let result =
            completed(execute(Some(&base), &source, settings(), false, None, 1, plan()).unwrap());
        assert_eq!(result.segments, expected, "point {stop}");
    }
}

#[test]
fn fresh_order_and_cached_old_version() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let old =
        completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap());
    let Outcome::Partial { id, next, .. } =
        execute(Some(&store), &source, settings(), true, None, 300, plan()).unwrap()
    else {
        panic!()
    };
    assert_ne!(id, old.id);
    assert_eq!(
        completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap()),
        old
    );
    let Outcome::Partial { id: resumed, .. } =
        execute(Some(&store), &source, settings(), true, None, 300, plan()).unwrap()
    else {
        panic!()
    };
    assert_eq!(id, resumed);
    let new = completed(
        execute(
            Some(&store),
            &source,
            settings(),
            true,
            Some(&next.after),
            1,
            plan(),
        )
        .unwrap(),
    );
    assert_eq!(id, new.id);
    assert_eq!(
        completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap()),
        new
    );
    let after = format!("{}.0", old.id);
    assert_eq!(
        completed(
            execute(
                Some(&store),
                &source,
                settings(),
                true,
                Some(&after),
                1,
                plan()
            )
            .unwrap()
        ),
        old
    );
    store.forget(&settings().recording).unwrap();
    let newest =
        completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap());
    assert_ne!(newest.id, old.id);
    assert_eq!(
        execute(
            Some(&store),
            &source,
            settings(),
            false,
            Some(&after),
            1,
            plan()
        ),
        Err(Error::StaleCursor)
    );
}

#[test]
fn deadline_empty_and_off() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let clock = FakeClock::default();
    let cancel = Cancel::new();
    let deadline = Deadline::new(&clock, clock.now());
    let mut backend = Fake::new(&clock, Duration::ZERO);
    let job = Job {
        store: Some(&store),
        settings: settings(),
        source: &source,
        fresh: false,
        after: None,
        deadline,
        cancel: &cancel,
        progress: &|_, _| {},
    };
    let Outcome::Partial {
        total,
        done_ms,
        next,
        ..
    } = run(
        &job,
        &mut || panic!("do not open"),
        &mut |_| {
            clock.advance(Duration::from_secs(470));
            Ok(plan())
        },
        &mut backend,
    )
    .unwrap()
    else {
        panic!()
    };
    assert_eq!((total, done_ms), (0, 0));
    assert!(next.after.ends_with(".0"));
    assert!(matches!(
        execute(None, &source, settings(), false, None, 300, plan()),
        Err(Error::Timeout(_))
    ));
    let mut empty = plan();
    empty.pieces.clear();
    empty.range = [0, 0];
    let mut different = settings();
    different.language = Some("en".into());
    assert!(
        completed(execute(Some(&store), &source, different, false, None, 1, empty).unwrap())
            .segments
            .is_empty()
    );
}

#[test]
fn pcm_overlap_recovery_matches_whole() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let mut p = plan();
    p.pieces[0].frames[1] = 24000;
    p.pieces[0].cut[1] = Some(20000);
    p.pieces[1].cut[0] = Some(20000);
    let expected =
        completed(execute(None, &source, settings(), false, None, 1, p.clone()).unwrap());
    let Outcome::Partial { next, segments, .. } = execute(
        Some(&store),
        &source,
        settings(),
        false,
        None,
        300,
        p.clone(),
    )
    .unwrap() else {
        panic!()
    };
    let Outcome::Done {
        transcript, from, ..
    } = execute(
        Some(&store),
        &source,
        settings(),
        false,
        Some(&next.after),
        1,
        p,
    )
    .unwrap()
    else {
        panic!()
    };
    assert_eq!(segments, transcript.segments[..from]);
    assert_eq!(transcript.segments, expected.segments);
}

#[test]
fn changed_source_and_cancellation_preserve_committed_prefix() {
    use crate::backend::{Identity, Request};
    struct Changing<'a> {
        inner: Fake<'a>,
        source: &'a Path,
        cancel: bool,
    }
    impl Backend for Changing<'_> {
        fn identity(&self) -> &Identity {
            self.inner.identity()
        }
        fn transcribe(&mut self, req: &Request<'_>) -> Result<Raw, Error> {
            let raw = self.inner.transcribe(req)?;
            if req.index == 1 {
                if self.cancel {
                    req.cancel.cancel();
                } else {
                    std::fs::write(self.source, b"changed longer").unwrap();
                }
            }
            Ok(raw)
        }
    }
    for cancel_only in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::write(&source, b"source").unwrap();
        let store = Store::new(root.path().join("store"));
        let clock = FakeClock::default();
        let cancel = Cancel::new();
        let mut backend = Changing {
            inner: Fake::new(&clock, Duration::ZERO),
            source: &source,
            cancel: cancel_only,
        };
        let pcm = vec![1; 48000];
        let job = Job {
            store: Some(&store),
            settings: settings(),
            source: &source,
            fresh: false,
            after: None,
            deadline: Deadline::new(&clock, clock.now()),
            cancel: &cancel,
            progress: &|_, _| {},
        };
        assert_eq!(
            run(
                &job,
                &mut || Ok(Box::new(Memory::new(&pcm, Origin::ZERO))),
                &mut |_| Ok(plan()),
                &mut backend
            ),
            Err(if cancel_only {
                Error::Cancelled
            } else {
                Error::Changed
            })
        );
        let mut work = store.begin(&settings()).unwrap();
        assert_eq!(
            work.resume(None).unwrap().unwrap().done().len(),
            if cancel_only { 2 } else { 1 }
        );
    }
}

#[cfg(unix)]
#[test]
fn subprocess_worker() {
    use crate::store::FaultPoint;
    let Some(root) = std::env::var_os("ENGINE_AUDIO_CHILD_ROOT") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let mode = std::env::var("ENGINE_AUDIO_CHILD_MODE").unwrap();
    let ready = root.join(format!("ready-{mode}"));
    let base = Store::new(root.join("store"));
    let s = settings();
    if mode == "hold" || mode == "different" {
        let mut s = s;
        if mode == "different" {
            s.language = Some("en".into());
        }
        let mut work = base.begin(&s).unwrap();
        let mut draft = work
            .create(
                &plan(),
                crate::transcript::Precision::Sentence,
                Source::read(&root.join("source")).unwrap(),
            )
            .unwrap();
        draft.commit(Raw::default()).unwrap();
        std::fs::write(&ready, b"ready").unwrap();
        for _ in 0..500 {
            if root.join(format!("release-{mode}")).exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("parent did not release child");
    }
    let selected = match mode.as_str() {
        "plan" => FaultPoint::Rename("plan.json"),
        "piece" => FaultPoint::Append,
        "commit" => FaultPoint::Rename("state.json"),
        "finish" => FaultPoint::Rename("transcript.json"),
        _ => panic!("unknown mode"),
    };
    let count = std::sync::atomic::AtomicUsize::new(0);
    let faulty = base.with_fault(move |point| {
        if point == selected
            && count.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                == usize::from(mode == "commit")
        {
            std::fs::write(&ready, b"ready").unwrap();
            std::thread::sleep(Duration::from_secs(10));
            panic!("parent did not kill child");
        }
        Ok(())
    });
    execute(
        Some(&faulty),
        &root.join("source"),
        s,
        false,
        None,
        1,
        plan(),
    )
    .unwrap();
}

#[cfg(unix)]
fn child_ready(root: &Path, mode: &str) -> std::process::Child {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "job::tests::subprocess_worker", "--nocapture"])
        .env("ENGINE_AUDIO_CHILD_ROOT", root)
        .env("ENGINE_AUDIO_CHILD_MODE", mode)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ready = root.join(format!("ready-{mode}"));
    for _ in 0..500 {
        if ready.exists() {
            return child;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("child exited: {status}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    panic!("child timed out");
}

#[cfg(unix)]
#[test]
fn sigkill_recovery() {
    use std::os::unix::process::ExitStatusExt;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let expected = completed(execute(None, &source, settings(), false, None, 1, plan()).unwrap());
    for mode in ["plan", "piece", "commit", "finish"] {
        let dir = root.path().join(mode);
        std::fs::create_dir(&dir).unwrap();
        let source = dir.join("source");
        std::fs::write(&source, b"source").unwrap();
        let mut child = child_ready(&dir, mode);
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        let store = Store::new(dir.join("store"));
        let actual =
            completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap());
        assert_eq!(actual.segments, expected.segments, "{mode}");
    }
}

#[cfg(unix)]
#[test]
fn concurrent_processes_and_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let old =
        completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap());
    let mut holder = child_ready(root.path(), "hold");
    let mut different = child_ready(root.path(), "different");
    assert!(matches!(store.begin(&settings()), Err(Error::Busy)));
    assert_eq!(store.current(&settings()).unwrap().unwrap().transcript, old);
    let busy = store.clear(None, true).unwrap()[0].cleared;
    assert_eq!((busy.removed, busy.kept), (0, 0));
    assert!(busy.busy > 0);
    for (mode, child) in [("hold", &mut holder), ("different", &mut different)] {
        std::fs::write(root.path().join(format!("release-{mode}")), b"release").unwrap();
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(store.clear(None, true).unwrap()[0].cleared.removed, 3);
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn many_partials_join_without_duplicate_segment_numbers() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let mut p = plan();
    p.range = [0, 80000];
    p.pieces.extend((3..5).map(|i| crate::plan::Piece {
        frames: [i * 16000, (i + 1) * 16000],
        cut: [None, None],
        speech: vec![[i * 16000, (i + 1) * 16000]],
    }));
    let expected =
        completed(execute(None, &source, settings(), false, None, 1, p.clone()).unwrap());
    let mut after = None::<String>;
    let mut all = vec![];
    for i in 0..5 {
        let out = execute(
            Some(&store),
            &source,
            settings(),
            false,
            after.as_deref(),
            300,
            p.clone(),
        )
        .unwrap();
        match out {
            Outcome::Partial {
                segments,
                next,
                done_ms,
                ..
            } => {
                assert_eq!(done_ms, (i + 1) * 1000);
                all.extend(segments);
                after = Some(next.after);
            }
            Outcome::Done {
                from, transcript, ..
            } => {
                assert_eq!(i, 4);
                all.extend_from_slice(&transcript.segments[from..]);
                assert_eq!(transcript.segments, expected.segments);
            }
        }
    }
    assert_eq!(all, expected.segments);
}

#[test]
fn backend_error_resumes_without_scanning_or_repeating_committed_piece() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let clock = FakeClock::default();
    let cancel = Cancel::new();
    let pcm = vec![1; 48000];
    let job = Job {
        store: Some(&store),
        settings: settings(),
        source: &source,
        fresh: false,
        after: None,
        deadline: Deadline::new(&clock, clock.now()),
        cancel: &cancel,
        progress: &|_, _| {},
    };
    let mut backend = Fake::new(&clock, Duration::ZERO);
    backend.fail_at = Some(1);
    let mut open = || Ok(Box::new(Memory::new(&pcm, Origin::ZERO)) as Box<dyn Pcm>);
    assert!(run(&job, &mut open, &mut |_| Ok(plan()), &mut backend).is_err());
    assert_eq!(backend.calls, vec![0, 1]);
    backend.fail_at = None;
    backend.calls.clear();
    assert!(matches!(
        run(
            &job,
            &mut open,
            &mut |_| panic!("do not scan again"),
            &mut backend
        ),
        Ok(Outcome::Done { .. })
    ));
    assert_eq!(backend.calls, vec![1, 2]);
}

#[test]
fn a_resumed_call_that_gets_nowhere_is_a_timeout() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let clock = FakeClock::default();
    let cancel = Cancel::new();
    let mut backend = Fake::new(&clock, Duration::ZERO);
    let mut job = Job {
        store: Some(&store),
        settings: settings(),
        source: &source,
        fresh: false,
        after: None,
        deadline: Deadline::new(&clock, clock.now()),
        cancel: &cancel,
        progress: &|_, _| {},
    };
    let mut slow = || {
        clock.advance(Duration::from_secs(470));
        Ok(Box::new(Memory::new(&[1; 48000], Origin::ZERO)) as Box<dyn Pcm>)
    };
    // 头一次还排了计划，算有进展
    let Outcome::Partial { next, .. } =
        run(&job, &mut slow, &mut |_| Ok(plan()), &mut backend).unwrap()
    else {
        panic!()
    };
    job.after = Some(&next.after);
    job.deadline = Deadline::new(&clock, clock.now());
    assert!(matches!(
        run(&job, &mut slow, &mut |_| panic!(), &mut backend),
        Err(Error::Timeout(_))
    ));
}

#[test]
fn all_pieces_committed_finishes_without_a_backend() {
    struct Missing<'a>(Fake<'a>);
    impl Backend for Missing<'_> {
        fn prepare(&mut self) -> Result<(), Error> {
            Err(Error::NoLocalModel("没装".into()))
        }
        fn identity(&self) -> &crate::backend::Identity {
            self.0.identity()
        }
        fn transcribe(&mut self, _: &Request<'_>) -> Result<Raw, Error> {
            panic!("nothing left to transcribe")
        }
    }
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let interrupted = store.clone().with_fault(|point| {
        if point == store::FaultPoint::Write("transcript.json") {
            Err(Error::Internal("故障".into()))
        } else {
            Ok(())
        }
    });
    let expected =
        completed(execute(None, &source, settings(), false, None, 1, plan()).unwrap()).segments;
    assert!(
        execute(
            Some(&interrupted),
            &source,
            settings(),
            false,
            None,
            1,
            plan()
        )
        .is_err()
    );
    let clock = FakeClock::default();
    let deadline = Deadline::new(&clock, clock.now());
    // 都转好了，过了期限也交
    clock.advance(Duration::from_secs(475));
    let cancel = Cancel::new();
    let out = run(
        &Job {
            store: Some(&store),
            settings: settings(),
            source: &source,
            fresh: false,
            after: None,
            deadline,
            cancel: &cancel,
            progress: &|_, _| {},
        },
        &mut || panic!("do not open"),
        &mut |_| panic!("do not scan"),
        &mut Missing(Fake::new(&clock, Duration::ZERO)),
    );
    assert_eq!(completed(out.unwrap()).segments, expected);
}

#[test]
fn a_slow_progress_callback_does_not_start_a_piece_past_the_deadline() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    let clock = FakeClock::default();
    let deadline = Deadline::new(&clock, clock.now());
    clock.advance(Duration::from_secs(469));
    let cancel = Cancel::new();
    let pcm = vec![1; 48000];
    let mut backend = Fake::new(&clock, Duration::from_secs(1));
    let out = run(
        &Job {
            store: Some(&store),
            settings: settings(),
            source: &source,
            fresh: false,
            after: None,
            deadline,
            cancel: &cancel,
            progress: &|_, _| clock.advance(Duration::from_secs(12)),
        },
        &mut || Ok(Box::new(Memory::new(&pcm, Origin::ZERO))),
        &mut |_| Ok(plan()),
        &mut backend,
    );
    assert!(matches!(out, Ok(Outcome::Partial { .. })));
    assert!(backend.calls.is_empty());
}

#[test]
fn a_cached_transcript_is_not_returned_after_the_deadline() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    std::fs::write(&source, b"source").unwrap();
    let store = Store::new(root.path().join("store"));
    completed(execute(Some(&store), &source, settings(), false, None, 1, plan()).unwrap());
    let cancel = Cancel::new();
    let run_at = |late: u64, store: &Store, clock: &FakeClock| {
        let deadline = Deadline::new(clock, clock.now());
        clock.advance(Duration::from_secs(late));
        run(
            &Job {
                store: Some(store),
                settings: settings(),
                source: &source,
                fresh: false,
                after: None,
                deadline,
                cancel: &cancel,
                progress: &|_, _| {},
            },
            &mut || panic!("do not open"),
            &mut |_| panic!("do not scan"),
            &mut Fake::new(clock, Duration::ZERO),
        )
    };
    let clock = FakeClock::default();
    completed(run_at(479, &store, &clock).unwrap());
    assert!(matches!(
        run_at(481, &store, &clock),
        Err(Error::Timeout(_))
    ));
    // 读稿的时候才到点。
    let clock = std::sync::Arc::new(FakeClock::default());
    let late = clock.clone();
    let slow = store.clone().with_fault(move |_| {
        late.advance(Duration::from_secs(10));
        Ok(())
    });
    assert!(matches!(run_at(475, &slow, &clock), Err(Error::Timeout(_))));
}
