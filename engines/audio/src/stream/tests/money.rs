//! 账本：被别人锁着、累计用量不齐、估值和报价。

use std::{fs::File, sync::Mutex};

use super::*;

/// 真的时间，另可往前拨：等锁要真的等。
struct Drift {
    start: Instant,
    ahead: Mutex<Duration>,
}

impl Clock for Drift {
    fn now(&self) -> Duration {
        self.start.elapsed() + *self.ahead.lock().unwrap()
    }
}

fn drift() -> (Arc<Drift>, Time) {
    let clock = Arc::new(Drift {
        start: Instant::now(),
        ahead: Mutex::default(),
    });
    let time = Time {
        clock: clock.clone(),
        epoch: Some(UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
    };
    (clock, time)
}

fn lock(desk: &Desk, file: &str) -> File {
    let file = File::open(desk.dir.path().join("engine-audio").join(file)).unwrap();
    file.lock().unwrap();
    file
}

fn seconds(n: u64) -> Options {
    Options {
        longest: Duration::from_secs(n),
        ..Options::default()
    }
}

#[test]
fn finishing_waits_for_a_busy_ledger_only_once() {
    let desk = Desk::new();
    let (clock, time) = drift();
    let mut session = desk.open(OPENAI, seconds(13), Prices::new(), time).unwrap();
    let twice = [(5200, TALK), (1000, 0)];
    for block in signal(&[twice[0], twice[1], twice[0], twice[1]]).chunks(1600) {
        session.push(block).unwrap();
        drain(&mut session);
    }
    // 推满：自己开始收尾，用掉 9 秒。
    session.push(&[0; 16_000]).unwrap();
    drain(&mut session);
    *clock.ahead.lock().unwrap() += Duration::from_secs(9);
    let busy = lock(&desk, "openai-ledger.jsonl");
    desk.fake.answer(0, Some("甲。"), 6.0);
    desk.fake.answer(1, Some("乙。"), 6.0);
    let start = Instant::now();
    let done = session.finish();
    let took = start.elapsed();
    assert!(took < Duration::from_millis(1500), "{took:?}");
    assert_eq!(done.end, End::Limit);
    assert_eq!(texts(&done.segments), ["甲。", "乙。"]);
    drop(busy);
    // 没写进去的留着估值，交回的用量和账本一致。
    let usage = done.usage.unwrap();
    assert!(usage.estimated);
    close(usage.usd, desk.total("openai"));
}

#[test]
fn cancelling_waits_for_a_busy_ledger_at_most_two_seconds() {
    let desk = Desk::new();
    let (clock, time) = drift();
    let mut session = desk.open(OPENAI, options(10), Prices::new(), time).unwrap();
    for block in signal(&[(5200, TALK), (1000, 0)]).chunks(1600) {
        session.push(block).unwrap();
        drain(&mut session);
    }
    desk.cancel.cancel();
    drain(&mut session);
    *clock.ahead.lock().unwrap() += Duration::from_millis(1700);
    let _busy = lock(&desk, "openai-ledger.jsonl");
    let start = Instant::now();
    assert_eq!(session.finish().end, End::Cancelled);
    let took = start.elapsed();
    assert!(took < Duration::from_millis(800), "{took:?}");
}

#[test]
fn a_busy_ledger_holds_back_sending_but_not_the_caller() {
    for file in ["bailian-ledger.jsonl", "bailian-holds.jsonl"] {
        let desk = Desk::new();
        let mut session = desk.start(BEIJING, 10).unwrap();
        // 账本文件到第一笔才有。
        File::options()
            .create(true)
            .append(true)
            .open(desk.dir.path().join("engine-audio").join(file))
            .unwrap();
        let busy = lock(&desk, file);
        session.push(&signal(&[(2000, TALK)])).unwrap();
        let start = Instant::now();
        assert_eq!(session.poll(), Poll::Pending);
        assert_eq!(session.poll(), Poll::Pending);
        let took = start.elapsed();
        assert!(took < Duration::from_millis(1000), "{took:?}");
        assert_eq!(desk.fake.0.borrow().sent.len(), 0, "没记上账就不发");
        drop(busy);
        assert_eq!(session.poll(), Poll::Pending);
        assert_eq!(desk.fake.0.borrow().sent.len(), 32_000);
        assert_eq!(desk.entries("bailian").len(), 1);
    }
}

#[test]
fn cancelling_while_waiting_for_the_ledger_sends_nothing() {
    let desk = Desk::new();
    let (_, time) = drift();
    let mut session = desk
        .open(BEIJING, options(10), Prices::new(), time)
        .unwrap();
    File::create(desk.dir.path().join("engine-audio/bailian-ledger.jsonl")).unwrap();
    let busy = lock(&desk, "bailian-ledger.jsonl");
    session.push(&signal(&[(10_000, TALK)])).unwrap();
    let cancel = desk.cancel.clone();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        cancel.cancel();
        std::thread::sleep(Duration::from_millis(40));
        drop(busy);
    });
    drain(&mut session);
    other.join().unwrap();
    desk.fake.0.borrow_mut().last = vec![Message::Done];
    let done = session.finish();
    assert_eq!(done.end, End::Cancelled);
    assert_eq!(desk.fake.0.borrow().sent.len(), 0);
    assert_eq!(done.gaps, [[0, 10_000]]);
    assert_eq!(desk.entries("bailian").len(), 0, "一点没发的撤掉");
}

#[test]
fn a_busy_ledger_at_the_end_does_not_pass_for_done() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    // 该续预占了，偏偏锁着。
    desk.clock.advance(Duration::from_secs(6 * 60));
    let busy = lock(&desk, "openai-holds.jsonl");
    session.push(&signal(&[(3000, TALK)])).unwrap();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(busy);
    });
    let done = session.finish();
    other.join().unwrap();
    assert_eq!(desk.fake.0.borrow().commits, [48_000]);
    assert_eq!(done.end, End::Timeout, "没人回话");
}

#[test]
fn nothing_is_sent_after_the_deadline() {
    let desk = Desk::new();
    let mut session = desk
        .open(BEIJING, seconds(5), Prices::new(), desk.time())
        .unwrap();
    desk.fake.0.borrow_mut().blocked = true;
    session.push(&signal(&[(5000, TALK)])).unwrap();
    drain(&mut session);
    desk.clock.advance(DRAIN + Duration::from_secs(1));
    desk.fake.0.borrow_mut().blocked = false;
    desk.fake.say(sentence(0, 1000, "早就到了。"));
    let done = session.finish();
    assert_eq!(done.end, End::Timeout);
    assert_eq!(texts(&done.segments), ["早就到了。"]);
    assert_eq!(desk.fake.0.borrow().sent.len(), 0);
}

#[test]
fn usage_going_backwards_or_incomplete_keeps_the_estimate() {
    let known = 60.0 * 0.8333e-6 + 10.0 * 0.625e-6;
    for last in [Some([0, 0]), None] {
        let desk = Desk::new();
        let mut session = desk.start(BEIJING, 10).unwrap();
        feed(&mut session, &desk.clock, &signal(&[(10_000, 0)]));
        desk.fake.say(used(5.0, Some([60, 10])));
        drain(&mut session);
        desk.fake.0.borrow_mut().last = vec![used(10.0, last), Message::Done];
        let done = session.finish();
        assert_eq!(done.end, End::Completed);
        let usage = done.usage.unwrap();
        assert!(usage.estimated && usage.usd >= known);
        close(usage.usd, desk.total("bailian"));
    }
}

#[test]
fn an_incomplete_receipt_is_not_added_to_the_estimate() {
    let desk = Desk::new();
    let mut session = desk
        .open(BEIJING, seconds(60), Prices::new(), desk.time())
        .unwrap();
    feed(&mut session, &desk.clock, &signal(&[(10_000, 0)]));
    desk.fake.say(Message::Used(Used {
        seconds: Some(10.0),
        tokens: [Some(120), None],
    }));
    drain(&mut session);
    feed(&mut session, &desk.clock, &signal(&[(1000, 0)]));
    assert_eq!(desk.fake.0.borrow().sent.len(), 11 * 16_000);
    desk.fake.0.borrow_mut().last = vec![used(11.0, Some([130, 5])), Message::Done];
    assert_eq!(session.finish().end, End::Completed);
}

#[test]
fn a_busy_ledger_does_not_hold_up_the_poll_that_ends_a_session() {
    let desk = Desk::new();
    let (_, time) = drift();
    let mut session = desk.open(OPENAI, seconds(5), Prices::new(), time).unwrap();
    for block in signal(&[(5000, TALK)]).chunks(1600) {
        session.push(block).unwrap();
        drain(&mut session);
    }
    let busy = lock(&desk, "openai-ledger.jsonl");
    desk.fake.answer(0, Some("甲。"), 5.0);
    let start = Instant::now();
    while session.poll() != Poll::Ended {}
    let took = start.elapsed();
    assert!(took < Duration::from_millis(700), "{took:?}");
    let done = session.finish();
    assert_eq!(
        (done.end, texts(&done.segments)),
        (End::Limit, vec!["甲。"])
    );
    drop(busy);
    close(done.usage.unwrap().usd, desk.total("openai"));
}

#[test]
fn a_receipt_pays_only_the_minutes_it_covers() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 2).unwrap();
    let start = desk.wall();
    feed(&mut session, &desk.clock, &signal(&[(90_000, 0)]));
    desk.fake.say(used(90.0, Some([1620, 450])));
    drain(&mut session);
    let cost = 1620.0 * 0.8333e-6 + 450.0 * 0.625e-6;
    let entries = desk.entries("bailian");
    close(entries[0].usd, cost * 60.0 / 90.0);
    assert!(!entries[0].estimated && entries[1].estimated);
    // 花的没到报价：接着收。
    feed(&mut session, &desk.clock, &signal(&[(1000, 0)]));
    desk.fake.0.borrow_mut().last = vec![used(91.0, Some([1640, 455])), Message::Done];
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    let entries = desk.entries("bailian");
    let total = 1640.0 * 0.8333e-6 + 455.0 * 0.625e-6;
    close(entries[0].usd, cost * 60.0 / 90.0);
    close(entries[1].usd, total - entries[0].usd);
    assert_eq!([entries[0].at, entries[1].at], [start, start + 60]);
    assert!(!done.usage.unwrap().estimated);
}

#[test]
fn bailian_quotes_follow_the_token_prices() {
    let mut prices = Prices::new();
    prices.set("bailian", "realtime-input-token", 0.001);
    let minute = Duration::from_secs(60);
    let usd = |prices: &Prices| quote(BEIJING, minute, prices).usd;
    close(usd(&prices), 60.0 * (20.0 * 0.001 + 10.0 * 0.625e-6));
    // 另写的秒价只能更高。
    prices.set("bailian", "second-realtime", 0.01);
    assert!(usd(&prices) > 1.2);
    prices.set("bailian", "second-realtime", 0.03);
    close(usd(&prices), 1.8);

    let mut prices = Prices::new();
    prices.set("bailian", "realtime-input-token", 0.001);
    let desk = Desk::new();
    let mut session = desk
        .open(BEIJING, seconds(60), prices, desk.time())
        .unwrap();
    feed(&mut session, &desk.clock, &signal(&[(1000, 0)]));
    desk.fake.say(used(1.0, Some([12, 0])));
    drain(&mut session);
    assert!(desk.total("bailian") >= 0.012);
    // 比报的上界还多：不再发。
    desk.fake.say(used(2.0, Some([80, 0])));
    drain(&mut session);
    let sent = desk.fake.0.borrow().sent.len();
    let _ = session.push(&[0; 1600]);
    drain(&mut session);
    assert_eq!(desk.fake.0.borrow().sent.len(), sent);
}

#[test]
fn openai_estimates_no_more_than_can_be_sent() {
    for model in [OpenAiModel::Transcribe, OpenAiModel::Live] {
        let desk = Desk::new();
        let service = Service::OpenAi(model);
        let mut session = desk
            .open(service, seconds(1), Prices::new(), desk.time())
            .unwrap();
        session.push(&signal(&[(1000, TALK)])).unwrap();
        drain(&mut session);
        let gone = Err(Fault::Disconnected);
        desk.fake.0.borrow_mut().inbox.push_back(gone);
        let done = session.finish();
        assert_eq!(done.end, End::Disconnected);
        let usage = done.usage.unwrap();
        close(usage.units, 1.0);
        close(usage.usd, desk.total("openai"));
        assert!(usage.usd <= second(service));
    }
}

/// 没有音频可发时也要续：预占 15 分钟过期。
#[test]
fn an_idle_bailian_session_keeps_its_hold() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 60).unwrap();
    feed(&mut session, &desk.clock, &signal(&[(2000, 0)]));
    let book = desk.ledger().book("audio", "bailian");
    for _ in 0..4 {
        desk.clock.advance(Duration::from_secs(4 * 60));
        drain(&mut session);
    }
    assert!(book.held(desk.time().wall()) > 0.0);
}

#[test]
fn a_ledger_busy_for_long_ends_the_session() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    File::create(desk.dir.path().join("engine-audio/bailian-ledger.jsonl")).unwrap();
    let _busy = lock(&desk, "bailian-ledger.jsonl");
    session.push(&signal(&[(2000, TALK)])).unwrap();
    let start = Instant::now();
    while session.push(&[]).is_ok() {
        drain(&mut session);
        assert!(start.elapsed() < Duration::from_secs(15));
    }
    desk.fake.0.borrow_mut().last = vec![Message::Done];
    let done = session.finish();
    assert_eq!((done.end, done.gaps), (End::Limit, vec![[0, 2000]]));
}
