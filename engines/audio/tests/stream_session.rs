//! 调用方看得到的流式接口：用模拟的服务走一场。
#![cfg(all(feature = "stream", feature = "samples"))]

use engine_audio::{
    Cancel,
    backend::Utterance,
    cloud::Region,
    stream::{
        Cloud, End, Options, Poll, Service, Session, StartError,
        fake::{FakeLive, Reply, When},
    },
};
use engine_core::{
    call::{Prices, Zeroizing},
    spend::Ledger,
};
use std::time::Duration;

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
    let mut session = Session::simulated(
        cloud(ledger.clone(), Prices::new()),
        live,
        options,
        Cancel::new(),
    )
    .unwrap();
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
    // 模拟的不记账
    let entries = ledger
        .book("audio", "bailian")
        .entries(std::time::UNIX_EPOCH);
    assert!(entries.is_empty());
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
}
