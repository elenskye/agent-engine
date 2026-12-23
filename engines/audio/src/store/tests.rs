use super::*;
use crate::{
    backend::Raw,
    plan::{Params, Plan},
    time::Origin,
};

pub(crate) fn settings() -> Settings {
    Settings {
        recording: "a".repeat(64),
        route: "local".into(),
        model: "fake-1".into(),
        region: None,
        language: None,
        track: 1,
        range: None,
        speakers: false,
        speaker_count: None,
    }
}

pub(crate) fn plan() -> Plan {
    Plan {
        version: crate::plan::VERSION,
        vad: "fake".into(),
        params: Params {
            on: 0.5,
            off: 0.3,
            min_silence_ms: 100,
            min_speech_ms: 100,
            pad_ms: 0,
        },
        origin: Origin::ZERO,
        range: [0, 48000],
        pieces: (0..3)
            .map(|i| crate::plan::Piece {
                frames: [i * 16000, (i + 1) * 16000],
                cut: [None, None],
                speech: vec![[i * 16000, (i + 1) * 16000]],
            })
            .collect(),
    }
}

const SOURCE: Source = Source {
    bytes: 10,
    modified_ns: 20,
};

#[test]
fn fingerprint_is_stable() {
    let mut s = settings();
    assert_eq!(
        s.fingerprint(),
        "7f80cd090eb1f263dfc8fd2e480ee926f7d294eb8f7473a9c0dbe1ef5108e405"
    );
    s.language = Some("auto".into());
    assert_eq!(
        s.fingerprint(),
        "7f80cd090eb1f263dfc8fd2e480ee926f7d294eb8f7473a9c0dbe1ef5108e405"
    );
    s.language = Some("zh".into());
    s.range = Some([16000, 32000]);
    assert_eq!(
        s.fingerprint(),
        "adc0d78bc898660634c678feebb83f8c51de60c615d419cf113fc090c7b72de0"
    );
}

#[test]
fn version_survives_clear_and_busy_work() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let mut work = store.begin(&s).unwrap();
    assert!(matches!(store.begin(&s), Err(Error::Busy)));
    let mut draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
    let id = draft.state().id();
    draft.commit(Raw::default()).unwrap();
    let done = store.forget(&s.recording).unwrap();
    assert_eq!((done.removed, done.busy), (0, 1));
    drop(draft);
    drop(work);
    assert_eq!(store.forget(&s.recording).unwrap().removed, 1);
    assert!(matches!(
        store.version(&s.recording, &id),
        Err(Error::StaleCursor)
    ));
    let mut work = store.begin(&s).unwrap();
    let draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
    assert_eq!(draft.state().version, 2);
}

#[test]
fn tracks_normalize_using_decoded_end() {
    let track = Track {
        origin: Origin::ZERO,
        frames: 960000,
    };
    assert_eq!(
        track.normalize(None, Some(59000)).unwrap(),
        Some([0, 944000])
    );
    assert_eq!(track.normalize(Some(0), Some(60000)).unwrap(), None);
    assert!(track.normalize(None, Some(0)).is_err());
    assert_eq!(track.normalize(None, None).unwrap(), None);
}

fn finish(work: &mut Work, plan: &Plan) -> Finished {
    let mut draft = work.create(plan, Precision::Sentence, SOURCE).unwrap();
    for _ in &plan.pieces {
        draft.commit(Raw::default()).unwrap();
    }
    draft.finish(vec![], 0).unwrap()
}

#[test]
fn damaged_and_future_versions() {
    for damage in [
        "state",
        "short",
        "line",
        "tail",
        "transcript",
        "half",
        "future",
        "field",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let s = settings();
        let mut work = store.begin(&s).unwrap();
        let id = if damage == "transcript" {
            finish(&mut work, &plan()).state.id()
        } else {
            let mut draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
            draft.commit(Raw::default()).unwrap();
            draft.state().id()
        };
        drop(work);
        let path = dir
            .path()
            .join(&s.recording)
            .join(format!("{}-1", s.fingerprint()));
        let state = path.join("state.json");
        let pieces = path.join("pieces.jsonl");
        match damage {
            "state" => fs::write(&state, b"{").unwrap(),
            "short" => fs::write(&pieces, b"").unwrap(),
            "line" => {
                let len = fs::metadata(&pieces).unwrap().len() as usize;
                fs::write(&pieces, vec![b'\n'; len]).unwrap();
            }
            "tail" => {
                use std::io::Write;
                fs::OpenOptions::new()
                    .append(true)
                    .open(&pieces)
                    .unwrap()
                    .write_all(b"garbage")
                    .unwrap();
            }
            "transcript" => fs::remove_file(path.join("transcript.json")).unwrap(),
            "half" => fs::remove_file(&state).unwrap(),
            _ => {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
                if damage == "future" {
                    value["format"] = 2.into();
                } else {
                    value["unknown"] = true.into();
                }
                fs::write(&state, serde_json::to_vec(&value).unwrap()).unwrap();
            }
        }
        let mut work = store.begin(&s).unwrap();
        let result = work.resume(None).unwrap();
        if damage == "tail" {
            let draft = result.unwrap();
            assert_eq!(draft.done().len(), 1);
            assert_eq!(
                fs::metadata(&pieces).unwrap().len(),
                draft.state().committed
            );
        } else {
            assert!(result.is_none(), "{damage}");
            assert!(store.current(&s).unwrap().is_none());
            let draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
            assert_eq!(draft.state().version, 2);
        }
        drop(work);
        if matches!(damage, "future" | "field") {
            assert!(matches!(
                store.version(&s.recording, &id),
                Err(Error::StaleCursor)
            ));
            store.forget(&s.recording).unwrap();
            assert!(state.exists());
        }
    }
}

#[test]
fn best_coverage_and_tracks_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let track = Track {
        origin: Origin::ZERO,
        frames: 48000,
    };
    store.save_track(&s.recording, 1, track).unwrap();
    assert_eq!(store.tracks(&s.recording).unwrap()[&1], track);
    let full = finish(&mut store.begin(&s).unwrap(), &plan());
    let mut short = s.clone();
    short.range = Some([0, 16000]);
    short.speakers = true;
    let mut p = plan();
    p.range = [0, 16000];
    p.pieces.truncate(1);
    let mut work = store.begin(&short).unwrap();
    let mut draft = work.create(&p, Precision::Sentence, SOURCE).unwrap();
    draft.commit(Raw::default()).unwrap();
    let short = draft.finish(vec![], 1).unwrap();
    assert_eq!(store.best(&s.recording, 1, None).unwrap().unwrap(), full);
    assert_eq!(
        store
            .best(&s.recording, 1, Some([0, 1000]))
            .unwrap()
            .unwrap(),
        short
    );
    assert_eq!(
        store
            .best(&s.recording, 1, Some([0, 1001]))
            .unwrap()
            .unwrap(),
        full
    );
    assert!(
        store
            .best(&s.recording, 1, Some([0, 3001]))
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn locks_are_close_on_exec_and_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("transcripts"));
    let s = settings();
    let mut work = store.begin(&s).unwrap();
    finish(&mut work, &plan());
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    drop(work);
    // 别的测试同时在起子进程时，那一瞬间锁也算被拿着：等一下再试
    let start = std::time::Instant::now();
    let mut acquired = store.begin(&s);
    while acquired.is_err() && start.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        acquired = store.begin(&s);
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(acquired.is_ok());
    let path = store.root.join(&s.recording);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(path.join(".lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(path.join(format!("{}-1/state.json", s.fingerprint())))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn clear_rechecks_age_and_recovers_interrupted_removal() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let f = finish(&mut store.begin(&s).unwrap(), &plan());
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(dir.path().join(&s.recording).join(".lock"))
        .unwrap();
    let cutoff = SystemTime::now() - Duration::from_secs(10);
    lock.set_modified(cutoff - Duration::from_secs(10)).unwrap();
    assert_eq!(store.clear(Some(cutoff), false).unwrap().len(), 1);
    assert!(store.current(&s).unwrap().is_some());
    assert!(store.clear(Some(cutoff), true).unwrap().is_empty());
    let interrupted = store.clone().with_fault(|point| {
        if point == Point::RemoveMoved {
            Err(Error::Internal("故障".into()))
        } else {
            Ok(())
        }
    });
    assert!(interrupted.clear(None, true).is_err());
    assert!(matches!(
        store.version(&s.recording, &f.state.id()),
        Err(Error::StaleCursor)
    ));
    assert_eq!(store.clear(None, true).unwrap()[0].cleared.removed, 1);
    assert!(entries(&dir.path().join(&s.recording)).unwrap().is_empty());
    let new = finish(&mut store.begin(&s).unwrap(), &plan());
    assert_eq!(new.state.version, 2);
}

#[test]
fn interrupted_counter_and_tail_cleanup_are_retryable() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let mut work = store.begin(&s).unwrap();
    let mut draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
    draft.commit(Raw::default()).unwrap();
    drop(draft);
    drop(work);
    let rec = dir.path().join(&s.recording);
    let key = s.fingerprint();
    let mut lock = fs::OpenOptions::new()
        .append(true)
        .open(rec.join(format!("{key}.lock")))
        .unwrap();
    lock.write_all(&[2, 0]).unwrap();
    drop(lock);
    let path = rec.join(format!("{key}-1/pieces.jsonl"));
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"tail")
        .unwrap();
    let faulty = store.clone().with_fault(|point| {
        if matches!(point, Point::Truncate | Point::CounterTruncate) {
            Err(Error::Internal("故障".into()))
        } else {
            Ok(())
        }
    });
    let mut work = faulty.begin(&s).unwrap();
    assert!(work.resume(None).is_err());
    assert!(work.create(&plan(), Precision::Sentence, SOURCE).is_err());
    drop(work);
    let mut work = store.begin(&s).unwrap();
    assert_eq!(work.resume(None).unwrap().unwrap().done().len(), 1);
    assert_eq!(
        work.create(&plan(), Precision::Sentence, SOURCE)
            .unwrap()
            .state()
            .version,
        2
    );
}

#[test]
fn interrupted_track_cache_can_be_recounted_or_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let track = Track {
        origin: Origin::ZERO,
        frames: 48000,
    };
    for point in [
        Point::Write("tracks.json"),
        Point::Rename("tracks.json"),
        Point::Sync("tracks.json"),
        Point::Touch,
    ] {
        let interrupted = store.clone().with_fault(move |p| {
            if p == point {
                Err(Error::Internal("故障".into()))
            } else {
                Ok(())
            }
        });
        assert!(interrupted.save_track(&s.recording, 1, track).is_err());
        store.save_track(&s.recording, 1, track).unwrap();
        assert_eq!(store.tracks(&s.recording).unwrap()[&1], track);
    }
    let interrupted = store.clone().with_fault(|p| {
        if p == Point::RemoveTracks {
            Err(Error::Internal("故障".into()))
        } else {
            Ok(())
        }
    });
    assert!(interrupted.clear(None, true).is_err());
    store.clear(None, true).unwrap();
    assert!(store.tracks(&s.recording).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn an_unreadable_version_is_not_taken_for_an_incomplete_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    let s = settings();
    let done = finish(&mut store.begin(&s).unwrap(), &plan());
    let path = dir
        .path()
        .join(&s.recording)
        .join(format!("{}-1", s.fingerprint()));
    let mode = |m| fs::set_permissions(&path, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let failed = store.begin(&s).is_err();
    let kept = path.exists();
    if kept {
        mode(0o700);
    }
    assert!(failed && kept);
    let work = store.begin(&s).unwrap();
    assert_eq!(work.current().unwrap().unwrap(), done);
}

#[test]
fn a_tampered_plan_is_not_resumed() {
    type Tamper = fn(&mut Plan);
    let tampers: [(&str, Tamper); 9] = [
        ("回头", |p| {
            p.pieces[1].frames = [0, 16000];
            p.pieces[1].speech = vec![[0, 16000]];
        }),
        ("没有切点的重叠", |p| {
            p.pieces[1].frames[0] = 8000;
        }),
        ("只有一边有切点", |p| {
            p.pieces[0].cut[1] = Some(16000)
        }),
        ("切点不在重叠里", |p| {
            p.pieces[0].cut[1] = Some(8000);
            p.pieces[1].cut[0] = Some(8000);
        }),
        ("有切点却没有重叠", |p| {
            p.pieces[0].cut[1] = Some(16000);
            p.pieces[1].cut[0] = Some(16000);
        }),
        ("切点不在重叠正中", |p| {
            p.pieces[1].frames[0] = 8000;
            p.pieces[1].speech = vec![[8000, 32000]];
            p.pieces[0].cut[1] = Some(9000);
            p.pieces[1].cut[0] = Some(9000);
        }),
        ("头一片左边有切点", |p| p.pieces[0].cut[0] = Some(0)),
        ("语音在片外", |p| p.pieces[1].speech = vec![[0, 16000]]),
        ("语音倒着", |p| {
            p.pieces[1].speech = vec![[30000, 20000]]
        }),
    ];
    for (name, tamper) in tampers {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let s = settings();
        let mut work = store.begin(&s).unwrap();
        let mut draft = work.create(&plan(), Precision::Sentence, SOURCE).unwrap();
        draft.commit(Raw::default()).unwrap();
        drop(draft);
        let path = dir
            .path()
            .join(&s.recording)
            .join(format!("{}-1/plan.json", s.fingerprint()));
        let mut p = plan();
        assert!(work.resume(None).unwrap().is_some());
        tamper(&mut p);
        fs::write(&path, serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(work.resume(None).unwrap().is_none(), "{name}");
    }
}

/// 排出来的计划都得过核对，不然没转完的稿接不下去。
#[test]
fn every_built_plan_is_accepted() {
    let mut state = 7u64;
    let mut next = |n: u64| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) % n
    };
    for case in 0..500 {
        let mut voice = Vec::new();
        for _ in 0..next(12) + 1 {
            for (cells, base) in [(next(700), 40), (next(900), 0)] {
                voice.extend((0..cells).map(|_| (base + next(60)) as f32 / 100.));
            }
        }
        let frames = (voice.len() as u64 * 256).saturating_sub(next(256));
        let activity = crate::plan::Activity {
            hop: 256,
            voice,
            frames,
        };
        let from = next(frames / 2 + 1);
        let range = [from, from + next(frames - from + 1)];
        let max = [4, 5, 4000, 16 * 700, 16 * 1100, 480_000][case % 6];
        let plan = crate::plan::build(
            &activity,
            "test",
            Origin::ZERO,
            range,
            (case % 13 > 0).then_some(max),
            &Params::DEFAULT,
        );
        let mut s = settings();
        s.range = Some(range);
        assert!(work::plan_matches(&s, &plan), "case {case}: {plan:?}");
    }
}
