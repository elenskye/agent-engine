//! 会话：假时钟、假连接、临时目录里的账本。样本值就是有声概率（`split::detector`）。

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Instant, UNIX_EPOCH},
};

use engine_core::spend::Entry;

mod money;

use super::{
    live::{Fault, Message, Used},
    split::tests::{TALK, signal},
    *,
};
use crate::{
    backend::{Identity, Request, Utterance, local_identity},
    cloud::{CloudError, Kind},
    job::FakeClock,
    time::FRAMES_PER_MS,
};

const BEIJING: Service = Service::Bailian(Region::Beijing);
const OPENAI: Service = Service::OpenAi(OpenAiModel::Transcribe);

/// 假连接和测试共用的一份。
#[derive(Default)]
struct Script {
    sent: Vec<i16>,
    /// 每次提交时一共发了多少。
    commits: Vec<usize>,
    inbox: VecDeque<Result<Message, Fault>>,
    blocked: bool,
    /// 叫停以后服务吐的。
    last: Vec<Message>,
    finished: bool,
    closed: bool,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<Script>>);

impl Live for Fake {
    fn send(&mut self, pcm: &[i16]) -> Result<bool, Fault> {
        let mut s = self.0.borrow_mut();
        assert!(!s.closed && !s.finished && !pcm.is_empty());
        if !s.blocked {
            s.sent.extend_from_slice(pcm);
        }
        Ok(!s.blocked)
    }
    fn commit(&mut self) -> Result<bool, Fault> {
        let mut s = self.0.borrow_mut();
        if !s.blocked {
            let sent = s.sent.len();
            s.commits.push(sent);
        }
        Ok(!s.blocked)
    }
    fn finish(&mut self) -> Result<bool, Fault> {
        let mut s = self.0.borrow_mut();
        if s.blocked {
            return Ok(false);
        }
        s.finished = true;
        let last = std::mem::take(&mut s.last);
        s.inbox.extend(last.into_iter().map(Ok));
        Ok(true)
    }
    fn poll(&mut self) -> Result<Option<Message>, Fault> {
        self.0.borrow_mut().inbox.pop_front().transpose()
    }
    fn close(&mut self) {
        self.0.borrow_mut().closed = true;
    }
}

impl Fake {
    fn say(&self, message: Message) {
        self.0.borrow_mut().inbox.push_back(Ok(message));
    }
    fn answer(&self, commit: u64, text: Option<&str>, seconds: f64) {
        self.say(piece(commit, text, seconds));
    }
}

fn piece(commit: u64, text: Option<&str>, seconds: f64) -> Message {
    Message::Piece {
        commit,
        text: text.map(Into::into),
        language: Some("zh".into()),
        seconds: Some(seconds),
    }
}

fn sentence(start_ms: u64, end_ms: u64, text: &str) -> Message {
    Message::Sentence(Utterance {
        start_ms,
        end_ms,
        text: text.into(),
        ..Utterance::default()
    })
}

fn used(seconds: f64, tokens: Option<[u64; 2]>) -> Message {
    Message::Used(Used {
        seconds: Some(seconds),
        tokens: tokens.map_or([None; 2], |t| t.map(Some)),
    })
}

/// 录一秒的报价。
fn second(service: Service) -> f64 {
    quote(service, Duration::from_secs(1), &Prices::new()).usd
}

struct Desk {
    dir: tempfile::TempDir,
    clock: Arc<FakeClock>,
    cancel: Cancel,
    fake: Fake,
}

impl Desk {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            clock: Arc::default(),
            cancel: Cancel::new(),
            fake: Fake::default(),
        }
    }
    fn time(&self) -> Time {
        Time {
            clock: self.clock.clone(),
            epoch: Some(UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
        }
    }
    fn ledger(&self) -> Ledger {
        Ledger::At(self.dir.path().into())
    }
    fn start(&self, service: Service, minutes: u64) -> Result<Session, StartError> {
        self.open(service, options(minutes), Prices::new(), self.time())
    }
    fn open(
        &self,
        service: Service,
        options: Options,
        prices: Prices,
        time: Time,
    ) -> Result<Session, StartError> {
        let cloud = Cloud {
            service,
            key: Zeroizing::new("k".into()),
            ledger: self.ledger(),
            app: "test".into(),
            prices,
            approved: false,
        };
        let fake = self.fake.clone();
        Session::cloud_at(cloud, options, self.cancel.clone(), time, |_| {
            Ok(Box::new(fake))
        })
    }
    fn local(&self, backend: Reader) -> Session {
        Session::local_at(
            Box::new(backend),
            options(60),
            self.cancel.clone(),
            self.time(),
        )
        .unwrap()
    }
    fn entries(&self, service: &str) -> Vec<Entry> {
        self.ledger()
            .book("audio", service)
            .entries(SystemTime::UNIX_EPOCH)
    }
    fn total(&self, service: &str) -> f64 {
        self.entries(service).iter().map(|e| e.usd).sum()
    }
    fn wall(&self) -> u64 {
        1_800_000_000 + self.clock.now().as_secs()
    }
}

fn options(minutes: u64) -> Options {
    Options {
        longest: Duration::from_secs(minutes * 60),
        ..Options::default()
    }
}

/// 照实时推：每 100 毫秒一块，推完就 `poll` 到没有为止。
fn feed(session: &mut Session, clock: &FakeClock, pcm: &[i16]) -> Vec<Poll> {
    let mut events = vec![];
    for block in pcm.chunks(1600) {
        clock.advance(Duration::from_millis(100));
        session.push(block).unwrap();
        events.extend(drain(session));
    }
    events
}

fn drain(session: &mut Session) -> Vec<Poll> {
    std::iter::from_fn(|| Some(session.poll()).filter(|e| !matches!(e, Poll::Pending)))
        .take_while(|e| *e != Poll::Ended)
        .collect()
}

fn texts(segments: &[Segment]) -> Vec<&str> {
    segments.iter().map(|s| s.text.as_str()).collect()
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} {b}");
}

/// 假的本机后端：一片一句，写着是第几次认的。
struct Reader {
    identity: Identity,
    calls: Rc<RefCell<Vec<usize>>>,
    clock: Arc<FakeClock>,
    took: Duration,
    /// 认第几次时叫取消。
    cancel_at: Option<(usize, Cancel)>,
    fail_at: Option<usize>,
    /// 第几次什么都没认出来。
    blank_at: Option<usize>,
}

impl Reader {
    fn new(desk: &Desk) -> Self {
        Self {
            identity: local_identity(),
            calls: Rc::default(),
            clock: desk.clock.clone(),
            took: Duration::from_millis(100),
            cancel_at: None,
            fail_at: None,
            blank_at: None,
        }
    }
}

impl Backend for Reader {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn transcribe(&mut self, request: &Request<'_>) -> Result<Raw, Error> {
        self.calls.borrow_mut().push(request.pcm.len());
        let n = self.calls.borrow().len();
        self.clock.advance(self.took);
        if let Some((at, cancel)) = &self.cancel_at
            && *at == n
        {
            cancel.cancel();
        }
        request.cancel.check()?;
        if self.fail_at == Some(n) {
            return Err(Error::Internal("坏了".into()));
        }
        if self.blank_at == Some(n) {
            return Ok(Raw::default());
        }
        Ok(Raw {
            utterances: vec![Utterance {
                start_ms: 0,
                end_ms: request.pcm.len() as u64 / FRAMES_PER_MS,
                text: format!("第{}次。", n),
                ..Utterance::default()
            }],
            language: Some("zh".into()),
            usage: None,
        })
    }
}

#[test]
fn local_gives_drafts_then_finals() {
    let desk = Desk::new();
    let reader = Reader::new(&desk);
    let calls = reader.calls.clone();
    let mut session = desk.local(reader);
    assert_eq!(calls.borrow().len(), 1, "开会话时先载入模型");
    let events = feed(
        &mut session,
        &desk.clock,
        &signal(&[(1000, 0), (7000, TALK), (1000, 0)]),
    );
    let drafts = events
        .iter()
        .filter(|e| matches!(e, Poll::Draft { text, .. } if !text.is_empty()))
        .count();
    assert_eq!(drafts, 3);
    let finals: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, Poll::Final(_)))
        .collect();
    assert_eq!(finals.len(), 1);
    assert_eq!(
        events.last(),
        Some(&Poll::Draft {
            start_ms: 0,
            text: String::new()
        }),
        "定稿以后收起临时文字"
    );
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert_eq!(done.segments.len(), 1);
    assert_eq!(done.segments[0].start_ms, 688);
    assert_eq!(done.language.as_deref(), Some("zh"));
    assert_eq!((done.usage, done.gaps), (None, vec![]));
}

#[test]
fn slow_drafts_back_off_to_a_tenth() {
    let desk = Desk::new();
    let mut reader = Reader::new(&desk);
    reader.took = Duration::from_millis(600);
    let calls = reader.calls.clone();
    let mut session = desk.local(reader);
    feed(&mut session, &desk.clock, &signal(&[(15_000, TALK)]));
    // 2 秒一次，然后每次隔 6 秒。
    assert_eq!(calls.borrow().len(), 1 + 3);
}

#[test]
fn a_minute_without_a_pause_keeps_moving() {
    let desk = Desk::new();
    let mut session = desk.local(Reader::new(&desk));
    let pcm = signal(&[(60_000, TALK)]);
    let mut pushed = 0;
    let mut stuck = 0;
    // 不按实时，能推就推。
    while pushed < pcm.len() {
        let to = (pushed + 48_000).min(pcm.len());
        match session.push(&pcm[pushed..to]) {
            Ok(()) => (pushed, stuck) = (to, 0),
            Err(PushError::Backpressure) => {
                stuck += 1;
                assert!(stuck < 5);
                drain(&mut session);
            }
            Err(PushError::Ended) => panic!(),
        }
    }
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert!(done.segments.len() >= 3);
    assert_eq!(done.segments.last().unwrap().end_ms, 60_000);
    assert!(done.segments.iter().zip(1..).all(|(s, n)| s.n == n));
}

#[test]
fn backpressure_takes_nothing() {
    let desk = Desk::new();
    let mut session = desk.local(Reader::new(&desk));
    session.push(&signal(&[(10_000, 0)])).unwrap();
    assert_eq!(session.push(&[0]), Err(PushError::Backpressure));
    assert_eq!(session.pushed, 160_000);
    drain(&mut session);
    session.push(&[0]).unwrap();
}

#[test]
fn cancelling_while_recognizing_keeps_the_words() {
    let desk = Desk::new();
    let mut reader = Reader::new(&desk);
    reader.cancel_at = Some((2, desk.cancel.clone()));
    let mut session = desk.local(reader);
    session
        .push(&signal(&[(1500, TALK), (1600, 0), (2000, TALK)]))
        .unwrap();
    assert!(matches!(session.poll(), Poll::Final(_)));
    assert_eq!(session.push(&[0]), Err(PushError::Ended));
    let done = session.finish();
    assert_eq!(done.end, End::Cancelled);
    assert_eq!(texts(&done.segments), ["第2次。"]);
    assert_eq!(done.gaps, [[2784, 5100]]);
}

#[test]
fn local_failure_keeps_earlier_finals_and_reports_the_gap() {
    let desk = Desk::new();
    let mut reader = Reader::new(&desk);
    reader.fail_at = Some(3);
    let mut session = desk.local(reader);
    let talk = [(1500, TALK), (1600, 0)];
    session
        .push(&signal(&[talk[0], talk[1], talk[0], talk[1]]))
        .unwrap();
    let events = drain(&mut session);
    assert_eq!(events.len(), 1);
    assert_eq!(session.poll(), Poll::Ended);
    let done = session.finish();
    assert_eq!(done.end, End::Failed(Error::Internal("坏了".into())));
    assert_eq!((done.segments.len(), done.gaps.len()), (1, 1));
}

#[test]
fn longest_takes_the_front_and_ends_by_itself() {
    let desk = Desk::new();
    let mut session = Session::local_at(
        Box::new(Reader::new(&desk)),
        Options {
            longest: Duration::from_secs(5),
            start_ms: 60_000,
            ..Options::default()
        },
        Cancel::new(),
        desk.time(),
    )
    .unwrap();
    session.push(&signal(&[(3000, TALK)])).unwrap();
    // 只收得下前 2 秒，剩下的从 `end_ms` 起另推。
    session.push(&signal(&[(5000, TALK)])).unwrap();
    assert_eq!(session.push(&[TALK]), Err(PushError::Ended));
    let events = drain(&mut session);
    assert!(matches!(&events[..], [Poll::Final(s)] if s.end_ms == 65_000));
    let done = session.finish();
    assert_eq!((done.end, done.end_ms), (End::Limit, 65_000));

    // 不推音频，墙上时间到了也停。
    let mut session = desk.local(Reader::new(&desk));
    desk.clock.advance(Duration::from_secs(3631));
    assert_eq!(session.push(&[0]), Err(PushError::Ended));
    assert_eq!(session.finish().end, End::Limit);
}

#[test]
fn bailian_settles_each_minute_and_the_rest_at_the_end() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    let start = desk.wall();
    let quiet = signal(&[(60_000, 0)]);
    let cost = |i: u64, o: u64| i as f64 * 0.8333e-6 + o as f64 * 0.625e-6;
    feed(&mut session, &desk.clock, &quiet);
    feed(&mut session, &desk.clock, &quiet[..16_000]);
    // 两笔都还是估值
    close(desk.total("bailian"), 120.0 * second(BEIJING));
    desk.fake.say(sentence(100, 900, "你好。"));
    desk.fake.say(used(60.0, Some([1000, 100])));
    drain(&mut session);
    let entries = desk.entries("bailian");
    close(entries[0].usd, cost(1000, 100));
    assert!(!entries[0].estimated && entries[1].estimated);
    feed(&mut session, &desk.clock, &quiet[16_000..]);
    // 最后一笔盖满了也不急着结：收尾还会多出几个 token。
    desk.fake.say(used(120.0, Some([2000, 200])));
    drain(&mut session);
    assert!(desk.entries("bailian")[1].estimated);
    desk.fake.0.borrow_mut().last = vec![used(120.0, Some([2000, 230])), Message::Done];
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    let entries = desk.entries("bailian");
    assert_eq!(entries.len(), 2);
    close(desk.total("bailian"), cost(2000, 230));
    close(entries[0].usd, cost(1000, 100));
    // 每一笔算在它开始的那一刻，24 小时窗口才滚得对。
    assert_eq!([entries[0].at, entries[1].at], [start, start + 60]);
    let usage = done.usage.unwrap();
    close(usage.usd, cost(2000, 230));
    close(usage.units, 120.0);
    assert!(!usage.estimated);
    assert_eq!(
        desk.ledger()
            .book("audio", "bailian")
            .held(desk.time().wall()),
        0.0
    );
}

#[test]
fn bailian_silence_costs_what_the_service_says() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    feed(&mut session, &desk.clock, &signal(&[(5000, 0)]));
    desk.fake.0.borrow_mut().last = vec![used(0.0, Some([0, 0])), Message::Done];
    let done = session.finish();
    assert!(done.segments.is_empty() && done.gaps.is_empty());
    close(done.usage.unwrap().usd, 0.0);
    close(desk.total("bailian"), 0.0);
}

#[test]
fn bailian_draft_and_offset() {
    let desk = Desk::new();
    let fake = desk.fake.clone();
    let mut session = Session::cloud_at(
        Cloud {
            service: BEIJING,
            key: Zeroizing::new(String::new()),
            ledger: Ledger::Off,
            app: String::new(),
            prices: Prices::new(),
            approved: false,
        },
        Options {
            start_ms: 60_000,
            ..Options::default()
        },
        Cancel::new(),
        desk.time(),
        |_| Ok(Box::new(fake)),
    )
    .unwrap();
    session.push(&signal(&[(2000, TALK)])).unwrap();
    for text in ["你", "你好"] {
        desk.fake.say(Message::Draft {
            start_ms: Some(300),
            commit: None,
            text: text.into(),
        });
    }
    assert_eq!(
        drain(&mut session),
        [Poll::Draft {
            start_ms: 60_300,
            text: "你好".into()
        }]
    );
    desk.fake.say(sentence(300, 1500, "你好。"));
    let events = drain(&mut session);
    assert!(matches!(&events[0], Poll::Final(s) if [s.start_ms, s.end_ms] == [60_300, 61_500]));
    assert_eq!(events.len(), 2);
}

#[test]
fn blocked_tail_times_out_with_everything_kept() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    feed(
        &mut session,
        &desk.clock,
        &signal(&[(2000, TALK), (2000, 0)]),
    );
    desk.fake.say(sentence(0, 2000, "头一句。"));
    desk.fake.0.borrow_mut().blocked = true;
    session.push(&signal(&[(1000, 0), (7000, TALK)])).unwrap();
    let before = desk.clock.now();
    let done = session.finish();
    let took = desk.clock.now() - before;
    assert!((DRAIN..DRAIN + Duration::from_millis(100)).contains(&took));
    assert_eq!(done.end, End::Timeout);
    assert_eq!(texts(&done.segments), ["头一句。"]);
    assert_eq!(done.gaps, [[4688, 12_000]]);
    assert!(desk.fake.0.borrow().closed);
    // 没有最后的回执：估值留着。
    close(desk.total("bailian"), 60.0 * second(BEIJING));
    assert!(done.usage.unwrap().estimated);
}

#[test]
fn finish_sends_what_is_queued_before_stopping() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    session.push(&signal(&[(9000, TALK)])).unwrap();
    desk.fake.0.borrow_mut().last = vec![used(9.0, None), Message::Done];
    assert_eq!(session.finish().end, End::Completed);
    assert_eq!(desk.fake.0.borrow().sent.len(), 144_000);
}

#[test]
fn disconnecting_keeps_what_already_arrived() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    session.push(&signal(&[(9000, TALK)])).unwrap();
    drain(&mut session);
    desk.fake.say(sentence(0, 5000, "收到了。"));
    desk.fake
        .0
        .borrow_mut()
        .inbox
        .push_back(Err(Fault::Disconnected));
    assert!(matches!(session.poll(), Poll::Final(_)));
    assert_eq!(session.poll(), Poll::Ended);
    let done = session.finish();
    assert_eq!(
        (done.end, done.gaps),
        (End::Disconnected, vec![[5000, 9000]])
    );
}

#[test]
fn three_hundred_unread_finals_survive() {
    let desk = Desk::new();
    let session = desk.start(BEIJING, 60).unwrap();
    for i in 0..300 {
        desk.fake.say(sentence(i * 1000, i * 1000 + 900, "一句。"));
    }
    desk.fake.0.borrow_mut().last = vec![Message::Done];
    let done = session.finish();
    assert_eq!((done.segments.len(), done.end), (300, End::Completed));
}

/// 说 5 秒、停 1 秒：收一片。
fn turn(session: &mut Session, desk: &Desk) -> Vec<Poll> {
    feed(session, &desk.clock, &signal(&[(5200, TALK), (1000, 0)]))
}

#[test]
fn openai_gives_results_in_order() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    for _ in 0..3 {
        turn(&mut session, &desk);
    }
    assert_eq!(desk.fake.0.borrow().commits.len(), 3);
    desk.fake.answer(2, Some("丙。"), 4.0);
    desk.fake.answer(1, None, 4.0);
    assert_eq!(drain(&mut session), []);
    desk.fake.answer(0, Some("甲。"), 4.0);
    desk.fake.answer(2, Some("又一个丙。"), 4.0);
    let events = drain(&mut session);
    assert!(events.iter().all(|e| matches!(e, Poll::Final(_))));
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert_eq!(texts(&done.segments), ["甲。", "丙。"]);
    assert_eq!([done.segments[0].n, done.segments[1].n], [1, 2]);
    assert_eq!(done.gaps, [[5888, 11_712]]);
    close(desk.total("openai"), 12.0 * 0.000_075);
    assert_eq!(desk.entries("openai").len(), 3);
    assert_eq!(done.language.as_deref(), Some("zh"));
}

#[test]
fn openai_sends_only_speech_as_it_comes() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    feed(
        &mut session,
        &desk.clock,
        &signal(&[(5000, 0), (96, TALK), (1000, 0)]),
    );
    assert_eq!(desk.entries("openai").len(), 0, "咳一声不花钱");
    feed(&mut session, &desk.clock, &signal(&[(2000, TALK)]));
    let sent = desk.fake.0.borrow().sent.len() as u64 / FRAMES_PER_MS;
    assert!((2200..=2320).contains(&sent), "{sent}");
    feed(
        &mut session,
        &desk.clock,
        &signal(&[(60_000, TALK), (2000, 0)]),
    );
    let script = desk.fake.0.borrow();
    // 两次强切，各重发一秒。
    assert_eq!(script.commits.len(), 3);
    let seconds = script.sent.len() as f64 / 16_000.0;
    assert!((64.5..65.0).contains(&seconds), "{seconds}");
}

#[test]
fn openai_draft_shows_the_first_unfinished_piece() {
    let desk = Desk::new();
    let mut session = desk.start(Service::OpenAi(OpenAiModel::Live), 10).unwrap();
    let draft = |commit, text: &str| {
        desk.fake.say(Message::Draft {
            start_ms: None,
            commit: Some(commit),
            text: text.into(),
        });
    };
    turn(&mut session, &desk);
    feed(&mut session, &desk.clock, &signal(&[(2000, TALK)]));
    draft(1, "second");
    assert_eq!(drain(&mut session), [], "前一片还没出字");
    draft(0, "first one");
    let shown = |start_ms, text: &str| Poll::Draft {
        start_ms,
        text: text.into(),
    };
    assert_eq!(drain(&mut session), [shown(0, "first one second")]);
    desk.fake.answer(0, Some("First one."), 4.0);
    let events = drain(&mut session);
    assert!(matches!(&events[0], Poll::Final(s) if s.text == "First one."));
    assert_eq!(events[1..], [shown(5888, "second")]);
}

#[test]
fn openai_stops_after_three_failures_in_a_row() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    for (i, text) in [None, None, Some("好。"), None, None, None]
        .iter()
        .enumerate()
    {
        turn(&mut session, &desk);
        desk.fake.answer(i as u64, *text, 4.0);
        drain(&mut session);
    }
    assert_eq!(session.push(&[0]), Err(PushError::Ended));
    let done = session.finish();
    assert!(matches!(done.end, End::Failed(Error::Cloud(_))));
    assert_eq!(texts(&done.segments), ["好。"]);
    assert_eq!(done.gaps.len(), 5);
}

#[test]
fn openai_limits_flights_and_skips_lost_answers() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 30).unwrap();
    for _ in 0..10 {
        turn(&mut session, &desk);
    }
    assert_eq!(desk.fake.0.borrow().commits.len(), 8);
    let sent = desk.fake.0.borrow().sent.len();
    for i in 1..8 {
        desk.fake.answer(i, Some("有。"), 4.0);
    }
    assert_eq!(drain(&mut session), []);
    assert_eq!(desk.fake.0.borrow().sent.len(), sent);
    desk.clock.advance(Duration::from_secs(30));
    assert_eq!(drain(&mut session).len(), 7);
    assert_eq!(desk.fake.0.borrow().commits.len(), 10);
    // 迟到的照样结清，不算第二遍。
    desk.fake.answer(0, Some("晚了。"), 4.0);
    desk.fake.answer(8, Some("有。"), 4.0);
    desk.fake.answer(9, Some("有。"), 4.0);
    let done = session.finish();
    assert_eq!((done.segments.len(), done.end), (9, End::Completed));
    assert_eq!(done.gaps, [[0, 5504]]);
    close(desk.total("openai"), 40.0 * 0.000_075);
}

#[test]
fn cancelling_collects_what_is_paid_and_sends_nothing() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    turn(&mut session, &desk);
    turn(&mut session, &desk);
    session.push(&signal(&[(3000, TALK)])).unwrap();
    let sent = desk.fake.0.borrow().sent.len();
    desk.fake.answer(0, Some("付过钱的。"), 4.0);
    desk.cancel.cancel();
    let before = desk.clock.now();
    let done = session.finish();
    assert_eq!(done.end, End::Cancelled);
    assert_eq!(texts(&done.segments), ["付过钱的。"]);
    assert_eq!(done.gaps.len(), 2);
    assert_eq!(desk.fake.0.borrow().sent.len(), sent);
    let took = desk.clock.now() - before;
    assert!(took >= CANCELLED && took < CANCELLED + Duration::from_millis(100));
    // 一笔结清，一笔没回执。
    close(desk.total("openai"), (4.0 + 28.0) * 0.000_075);

    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    feed(&mut session, &desk.clock, &signal(&[(3000, TALK)]));
    desk.fake.0.borrow_mut().last = vec![
        sentence(0, 3000, "尾巴。"),
        used(3.0, Some([60, 30])),
        Message::Done,
    ];
    desk.cancel.cancel();
    let done = session.finish();
    assert_eq!(
        (done.end, texts(&done.segments)),
        (End::Cancelled, vec!["尾巴。"])
    );
    assert!(!done.usage.unwrap().estimated);
}

#[test]
fn coming_back_late_renews_before_sending() {
    for (service, name) in [(BEIJING, "bailian"), (OPENAI, "openai")] {
        for refused in [true, false] {
            let desk = Desk::new();
            let mut session = desk.start(service, 50).unwrap();
            feed(&mut session, &desk.clock, &signal(&[(2000, TALK)]));
            let sent = desk.fake.0.borrow().sent.len();
            desk.clock.advance(Duration::from_secs(16 * 60));
            let spent = Usage {
                service: name.into(),
                unit: "x".into(),
                units: 1.0,
                usd: if refused { 19.999 } else { 1.0 },
                estimated: false,
            };
            let mut entry = Entry::of("别人", &spent);
            entry.at = desk.wall();
            desk.ledger().book("audio", name).record(&entry).unwrap();
            session.push(&signal(&[(2000, TALK)])).unwrap();
            drain(&mut session);
            assert_eq!(desk.fake.0.borrow().sent.len() == sent, refused);
            if refused {
                assert_eq!(session.push(&[0]), Err(PushError::Ended));
                desk.fake.0.borrow_mut().last = vec![Message::Done];
                let done = session.finish();
                assert_eq!(done.end, End::Limit);
                assert_eq!(done.gaps.len(), 1);
            }
        }
    }
}

#[test]
fn spending_more_than_quoted_stops() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 3).unwrap();
    feed(&mut session, &desk.clock, &signal(&[(61_000, 0)]));
    desk.fake.say(used(60.0, Some([10_000, 1000])));
    drain(&mut session);
    assert_eq!(session.push(&[0; 1600]), Err(PushError::Ended));
    desk.fake.0.borrow_mut().last = vec![Message::Done];
    assert_eq!(session.finish().end, End::Limit);
}

#[test]
fn unsent_estimates_are_taken_back() {
    for service in [BEIJING, OPENAI] {
        let desk = Desk::new();
        let mut session = desk.start(service, 10).unwrap();
        desk.fake.0.borrow_mut().blocked = true;
        session.push(&signal(&[(2000, TALK)])).unwrap();
        drain(&mut session);
        let name = if service == OPENAI {
            "openai"
        } else {
            "bailian"
        };
        assert_eq!(desk.entries(name).len(), 1, "先记估值再发");
        drop(session);
        assert_eq!(desk.entries(name).len(), 0);
        assert!(desk.fake.0.borrow().closed);
    }
}

#[test]
fn dropping_gives_up_on_a_busy_ledger() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    desk.fake.0.borrow_mut().blocked = true;
    session.push(&signal(&[(2000, TALK)])).unwrap();
    drain(&mut session);
    let book = desk.ledger().book("audio", "bailian");
    let holds = desk.dir.path().join("engine-audio/bailian-holds.jsonl");
    let locks = [book.path().unwrap(), &holds].map(|path| {
        let file = std::fs::File::open(path).unwrap();
        file.lock().unwrap();
        file
    });
    let start = Instant::now();
    drop(session);
    assert!(start.elapsed() < Duration::from_millis(600));
    drop(locks);
    assert_eq!(desk.entries("bailian").len(), 1, "撤不掉就留着估值");
}

#[test]
fn panicking_never_waits_for_the_ledger() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    session.push(&signal(&[(2000, TALK)])).unwrap();
    drain(&mut session);
    let book = desk.ledger().book("audio", "bailian");
    let lock = std::fs::File::open(book.path().unwrap()).unwrap();
    let holds = std::fs::File::open(desk.dir.path().join("engine-audio/bailian-holds.jsonl"));
    let holds = holds.unwrap();
    lock.lock().unwrap();
    holds.lock().unwrap();
    let start = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _session = session;
        panic!("故意的");
    }));
    assert!(result.is_err());
    assert!(start.elapsed() < Duration::from_millis(200));
    drop((lock, holds));
    assert!(desk.fake.0.borrow().closed);
    close(desk.total("bailian"), 60.0 * second(BEIJING));
}

#[test]
fn starting_asks_refuses_or_fails_before_connecting() {
    let desk = Desk::new();
    let cloud = |service, approved| Cloud {
        service,
        key: Zeroizing::new(String::new()),
        ledger: desk.ledger(),
        app: String::new(),
        prices: Prices::new(),
        approved,
    };
    let start = |cloud, minutes, reply: Result<(), Error>| {
        let fake = desk.fake.clone();
        let mut connected = false;
        let result = Session::cloud_at(cloud, options(minutes), Cancel::new(), desk.time(), |_| {
            connected = true;
            reply.map(|()| Box::new(fake) as Box<dyn Live>)
        });
        (result.err(), connected)
    };
    // 50 小时才过 3 美元的线。
    let (error, connected) = start(cloud(BEIJING, false), 3000, Ok(()));
    let Some(StartError::Ask { quote, .. }) = error else {
        panic!()
    };
    close(quote.usd, 180_000.0 * second(BEIJING));
    assert!(!connected);
    assert!(start(cloud(BEIJING, true), 3000, Ok(())).0.is_none());
    let (error, connected) = start(cloud(OPENAI, false), 56, Ok(()));
    assert!(matches!(
        error,
        Some(StartError::Failed(Error::TooLarge(_)))
    ));
    assert!(!connected);
    let auth = Error::Cloud(CloudError::new(Kind::Auth, "Key 不对"));
    let (error, _) = start(cloud(OPENAI, false), 55, Err(auth));
    assert!(matches!(error, Some(StartError::Failed(Error::Cloud(_)))));
    let book = desk.ledger().book("audio", "openai");
    assert_eq!(book.held(desk.time().wall()), 0.0, "没连上就放开预占");
}

#[test]
fn quotes_cover_the_upper_bound() {
    let hour = Duration::from_secs(3600);
    let mut prices = Prices::new();
    let usd = |service, prices: &Prices| quote(service, hour, prices).usd;
    close(
        usd(BEIJING, &prices),
        3600.0 * (20.0 * 0.8333e-6 + 10.0 * 0.625e-6),
    );
    let singapore = usd(Service::Bailian(Region::Singapore), &prices);
    close(singapore, 3600.0 * (20.0 * 0.9418e-6 + 10.0 * 0.7089e-6));
    close(usd(OPENAI, &prices), 0.3375);
    let live = Service::OpenAi(OpenAiModel::Live);
    assert_eq!(quote(live, hour, &prices).unit, "second-live");
    prices.set("openai", "second-realtime", 0.001);
    close(usd(OPENAI, &prices), 4.5);
    assert_eq!(
        quote(BEIJING, Duration::from_millis(1500), &prices).units,
        2.0
    );
}

#[test]
fn a_ten_second_block_fits_once_the_backlog_is_done() {
    for service in [None, Some(OPENAI), Some(BEIJING)] {
        let desk = Desk::new();
        let mut session = match service {
            None => desk.local(Reader::new(&desk)),
            Some(service) => desk.start(service, 10).unwrap(),
        };
        session.push(&signal(&[(100, 0)])).unwrap();
        drain(&mut session);
        session.push(&signal(&[(10_000, 0)])).unwrap();
        assert_eq!(session.push(&[0; 1600]), Err(PushError::Backpressure));
    }
}

#[test]
fn blank_answers_are_gaps_but_not_failures() {
    let desk = Desk::new();
    let mut session = desk.start(OPENAI, 10).unwrap();
    for i in 0..4 {
        turn(&mut session, &desk);
        desk.fake.answer(i, Some(" "), 4.0);
        drain(&mut session);
    }
    turn(&mut session, &desk);
    desk.fake.answer(4, Some("有了。"), 4.0);
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert_eq!(texts(&done.segments), ["有了。"]);
    assert_eq!(done.gaps.len(), 4);
}

#[test]
fn short_speech_that_was_never_sent_is_a_gap() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    desk.fake.0.borrow_mut().blocked = true;
    session.push(&signal(&[(496, TALK)])).unwrap();
    let gone = Err(Fault::Disconnected);
    desk.fake.0.borrow_mut().inbox.push_back(gone);
    assert_eq!(session.poll(), Poll::Ended);
    let done = session.finish();
    assert_eq!((done.end, done.gaps), (End::Disconnected, vec![[0, 496]]));
}

#[test]
fn late_bailian_sentences_keep_their_words_and_never_go_back() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    session.push(&signal(&[(5000, TALK)])).unwrap();
    desk.fake.say(sentence(2000, 3000, "乙。"));
    desk.fake.say(sentence(0, 1500, "甲。"));
    desk.fake.say(sentence(3000, 5000, "丙。"));
    drain(&mut session);
    let segments = session.finish().segments;
    assert_eq!(texts(&segments), ["乙。", "甲。", "丙。"]);
    assert!(segments.windows(2).all(|w| w[0].end_ms <= w[1].start_ms));
    assert!(segments.iter().all(|s| s.start_ms <= s.end_ms));
}

/// 一句句短话，每片都够出临时文字：慢的机器上也不能超过一成。
#[test]
fn slow_drafts_back_off_across_pieces() {
    let desk = Desk::new();
    let mut reader = Reader::new(&desk);
    reader.took = Duration::from_millis(600);
    let calls = reader.calls.clone();
    let mut session = desk.local(reader);
    let mut finals = 0;
    for _ in 0..25 {
        let events = feed(
            &mut session,
            &desk.clock,
            &signal(&[(2400, TALK), (1600, 0)]),
        );
        finals += events
            .iter()
            .filter(|e| matches!(e, Poll::Final(_)))
            .count();
    }
    assert_eq!(finals, 25);
    let drafts = calls.borrow().len() - 1 - finals;
    assert!((8..=16).contains(&drafts), "100 秒里 {drafts} 次");
}

/// 写不出去的时候只是积着：不多记账、不丢，通了接着发。
#[test]
fn a_stalled_connection_just_waits() {
    let desk = Desk::new();
    let mut session = desk.start(BEIJING, 10).unwrap();
    feed(&mut session, &desk.clock, &signal(&[(2000, TALK)]));
    desk.fake.0.borrow_mut().blocked = true;
    session.push(&signal(&[(10_000, TALK)])).unwrap();
    let ledger = desk.dir.path().join("engine-audio/bailian-ledger.jsonl");
    let before = std::fs::read(&ledger).unwrap();
    for _ in 0..200 {
        desk.clock.advance(Duration::from_millis(100));
        assert_eq!(session.push(&[TALK; 1600]), Err(PushError::Backpressure));
        assert_eq!(session.poll(), Poll::Pending);
    }
    assert_eq!(std::fs::read(&ledger).unwrap(), before);
    desk.fake.0.borrow_mut().blocked = false;
    drain(&mut session);
    assert_eq!(desk.fake.0.borrow().sent.len(), 192_000);
}

#[test]
fn speech_sent_but_never_finalized_is_a_gap() {
    // 说了多久（毫秒）、定稿到哪、漏了哪段
    for (talk, covered, gaps) in [
        (&[(496, TALK)][..], None, vec![[0, 496]]),
        (&[(5000, TALK)], None, vec![[0, 5000]]),
        // 正常说完，只比句尾多出一点
        (&[(5000, TALK)], Some(4950), vec![]),
        (&[(5000, TALK)], Some(4800), vec![]),
        (&[(5000, TALK), (2000, 0)], Some(4800), vec![]),
        // 半句没出字
        (&[(5000, TALK)], Some(4500), vec![[4500, 5000]]),
        // 后一句再短也没听过；定稿只碰到它垫的边
        (
            &[(2000, TALK), (400, 0), (320, TALK), (2000, 0)],
            Some(2100),
            vec![[2200, 3040]],
        ),
        (
            &[(2000, TALK), (400, 0), (320, TALK), (2000, 0)],
            Some(2300),
            vec![[2300, 3040]],
        ),
    ] {
        let desk = Desk::new();
        let mut session = desk.start(BEIJING, 10).unwrap();
        let pcm = signal(talk);
        feed(&mut session, &desk.clock, &pcm);
        assert_eq!(desk.fake.0.borrow().sent.len(), pcm.len());
        if let Some(end) = covered {
            desk.fake.say(sentence(0, end, "收到了。"));
        }
        let gone = Err(Fault::Disconnected);
        desk.fake.0.borrow_mut().inbox.push_back(gone);
        let done = session.finish();
        assert_eq!(done.end, End::Disconnected);
        assert_eq!(done.gaps, gaps, "{talk:?} {covered:?}");
    }
}

#[test]
fn local_blanks_are_gaps_but_not_failures() {
    let desk = Desk::new();
    let mut session = desk.local(Reader {
        blank_at: Some(2),
        ..Reader::new(&desk)
    });
    session
        .push(&signal(&[(2000, TALK), (2000, 0), (2000, TALK)]))
        .unwrap();
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert_eq!(texts(&done.segments), ["第3次。"]);
    assert_eq!(done.gaps.len(), 1);
    assert_eq!(done.gaps[0][0], 0);
}
