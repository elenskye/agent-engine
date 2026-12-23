//! 调用方看得到的流式接口：用模拟的服务走一场。
#![cfg(all(feature = "stream", feature = "samples"))]

use engine_audio::{
    Cancel,
    backend::Utterance,
    cloud::Region,
    stream::{
        Cloud, End, Finished, Options, Poll, PushError, Service, Session, StartError,
        fake::{FakeLive, Reply, When},
    },
};
use engine_core::{
    call::{Prices, Zeroizing},
    spend::Ledger,
};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    time::Duration,
};

fn cloud(ledger: Ledger, prices: Prices) -> Cloud {
    Cloud {
        service: Service::Bailian(Region::Beijing),
        key: Zeroizing::new("假的".into()),
        ledger,
        app: "测试".into(),
        prices,
        approved: false,
    }
}

#[test]
fn an_app_can_drive_a_simulated_session() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::At(dir.path().into());
    let sentence = |start_ms, end_ms, text: &str| {
        Reply::Sentence(Utterance {
            start_ms,
            end_ms,
            speaker: None,
            text: text.into(),
            words: vec![],
        })
    };
    let live = FakeLive::new([
        (
            When::Frames(8_000),
            Reply::Draft {
                start_ms: Some(0),
                commit: None,
                text: "大家".into(),
            },
        ),
        (When::Frames(16_000), sentence(0, 900, "大家好。")),
        (When::Finish, sentence(1_000, 1_900, "开始吧。")),
        (
            When::Finish,
            Reply::Used {
                seconds: 1.9,
                tokens: Some([24, 8]),
            },
        ),
        (When::Finish, Reply::Done),
    ]);
    let options = Options {
        start_ms: 60_000,
        ..Options::default()
    };
    let mut session =
        Session::simulated(cloud(ledger, Prices::new()), live, options, Cancel::new()).unwrap();
    let (mut drafts, mut finals) = (vec![], vec![]);
    for _ in 0..20 {
        session.push(&[0; 1_600]).unwrap();
        loop {
            match session.poll() {
                Poll::Draft { text, .. } => drafts.push(text),
                Poll::Final(segment) => finals.push(segment),
                Poll::Pending => break,
                Poll::Ended => panic!("还没停"),
            }
        }
    }
    let done = session.finish();
    assert_eq!(drafts, ["大家", ""]);
    assert_eq!(finals.len(), 1);
    assert_eq!(finals[..], done.segments[..1]);
    let lines: Vec<_> = done
        .segments
        .iter()
        .map(|s| (s.n, s.start_ms, s.text.as_str()))
        .collect();
    assert_eq!(lines, [(1, 60_000, "大家好。"), (2, 61_000, "开始吧。")]);
    assert_eq!(done.end, End::Completed);
    assert!(done.usage.unwrap().usd > 0.0);
    assert_eq!(done.end_ms, 62_000);
    // 模拟的不碰磁盘
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_expensive_session_asks_before_anything_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut prices = Prices::new();
    prices.set("bailian", "second-realtime", 0.01);
    let result = Session::simulated(
        cloud(Ledger::At(dir.path().into()), prices),
        FakeLive::new([]),
        Options {
            longest: Duration::from_secs(3600),
            ..Options::default()
        },
        Cancel::new(),
    );
    match result {
        Err(StartError::Ask { quote, .. }) => assert!((quote.usd - 36.0).abs() < 1e-9),
        _ => panic!("应该先问"),
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// `docs/toolkit.md`「流式接口」里的循环，照抄的；改了一处，另一处也改。
fn run(mut session: Session, audio: Receiver<Vec<i16>>, mut handle: impl FnMut(Poll)) -> Finished {
    loop {
        match audio.recv_timeout(Duration::from_millis(20)) {
            Ok(block) => {
                while let Err(PushError::Backpressure) = session.push(&block) {
                    handle(session.poll());
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        loop {
            match session.poll() {
                Poll::Pending => break,
                Poll::Ended => return session.finish(),
                event => handle(event),
            }
        }
    }
    session.finish()
}

#[test]
fn the_documented_loop_runs_on_two_threads() {
    // `longest` 是 `None` 时录音线程自己停；另一次由会话先停。
    for longest in [None, Some(Duration::from_secs(2))] {
        let (tx, rx) = sync_channel(4);
        let recorder = std::thread::spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(1));
                if tx.send(vec![0; 1_600]).is_err() {
                    return;
                }
            }
        });
        let said = |i: u64| Utterance {
            start_ms: i * 1_000,
            end_ms: i * 1_000 + 900,
            speaker: None,
            text: format!("第 {i} 句。"),
            words: vec![],
        };
        let live = FakeLive::new([
            (When::Frames(16_000), Reply::Sentence(said(0))),
            (When::Finish, Reply::Sentence(said(1))),
            (When::Finish, Reply::Done),
        ]);
        let options = Options {
            longest: longest.unwrap_or(Duration::from_secs(60)),
            ..Options::default()
        };
        let cloud = cloud(Ledger::Off, Prices::new());
        let mut session = Session::simulated(cloud, live, options, Cancel::new()).unwrap();
        if longest.is_none() {
            // 先积满 10 秒：第一块会碰上 `Backpressure`。
            session.push(&[0; 160_000]).unwrap();
        }
        let mut finals = 0;
        let done = run(session, rx, |event| {
            finals += usize::from(matches!(event, Poll::Final(_)));
        });
        recorder.join().unwrap();
        assert_eq!(done.segments.len(), 2);
        assert!(finals >= 1);
        let expected = longest.map_or((End::Completed, 13_000), |_| (End::Limit, 2_000));
        assert_eq!((done.end, done.end_ms), expected);
    }
}
