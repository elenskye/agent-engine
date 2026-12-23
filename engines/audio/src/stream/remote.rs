//! 云端的两条路：百炼全部音频原样发、一句句收；OpenAI 自己切片，一片提交一次。

use std::{collections::VecDeque, time::Duration};

use super::{
    End, LOCK, Lane, Mode, Output, Step, Stop, Time, Turn,
    live::{Fault, Live, Message},
    meter::{Denied, MINUTE, Meter},
    split::{Limits, Slice, Splitter},
};
use crate::{
    Error,
    backend::{Raw, Utterance},
    cloud::{CloudError, Kind},
    plan::Piece,
    time::{FRAMES_PER_MS, Frame, RATE},
};

/// 一次最多交给连接多少：100 毫秒。
const BLOCK: usize = RATE as usize / 10;
const SECOND: Frame = RATE as Frame;
/// OpenAI 在途的提交最多几个、一次最多等多久、连着几片没结果就停。
const IN_FLIGHT: usize = 8;
const ANSWER: Duration = Duration::from_secs(60);
const FAILURES: u32 = 3;
/// 百炼的句尾比语音检测早这么多以内，算说完了。
const TAIL: Frame = 300 * FRAMES_PER_MS;

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Self {
        Self::End(match fault {
            Fault::Disconnected => End::Disconnected,
            Fault::Failed(e) => End::Failed(e),
        })
    }
}

/// 记账这一步过没过：账本正忙是 `false`，这次先不发。
fn allowed(result: Result<(), Denied>) -> Result<bool, Stop> {
    match result {
        Ok(()) => Ok(true),
        Err(Denied::Busy) => Ok(false),
        Err(Denied::Refused) => Err(Stop::Limit),
    }
}

/// 连接和它的账，一起收场。
struct Wire {
    live: Box<dyn Live>,
    meter: Meter,
    time: Time,
    closed: bool,
}

impl Wire {
    fn new(live: Box<dyn Live>, meter: Meter, time: Time) -> Self {
        Self {
            live,
            meter,
            time,
            closed: false,
        }
    }

    fn close(&mut self, until: Duration) {
        self.closed = true;
        self.live.close();
        self.meter.close(until);
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        if std::thread::panicking() {
            self.live.close();
            // 展开时等锁会把线程卡住：估值和预占都留着。
            self.meter.abandon();
        } else {
            self.close(self.time.now() + LOCK);
        }
    }
}

/// 一段有人说话的音频：垫了边的，和没垫的。
struct Voiced {
    padded: [Frame; 2],
    spoken: [Frame; 2],
}

pub(super) struct Bailian {
    wire: Wire,
    /// 还没发的。
    queue: Vec<i16>,
    sent: Frame,
    /// 第几分钟的估值已经记了。
    begun: u64,
    longest: Frame,
    told: bool,
    done: bool,
    /// 只用来知道哪里有人说话：断了的时候说得出漏了哪几段。
    splitter: Splitter,
    heard: Vec<Voiced>,
    /// 定稿到哪了。
    covered: Frame,
}

impl Bailian {
    pub fn new(live: Box<dyn Live>, meter: Meter, longest: Frame, time: Time) -> Self {
        Self {
            wire: Wire::new(live, meter, time),
            queue: vec![],
            sent: 0,
            begun: 0,
            longest,
            told: false,
            done: false,
            splitter: Splitter::new(Limits::DEFAULT),
            heard: vec![],
            covered: 0,
        }
    }

    fn note(&mut self, slice: Slice) {
        let both = slice.piece.speech.into_iter().zip(slice.spoken);
        self.heard
            .extend(both.map(|(padded, spoken)| Voiced { padded, spoken }));
    }

    fn receive(&mut self, out: &mut Output) -> Result<(), Stop> {
        while !self.done {
            match self.wire.live.poll()? {
                None => break,
                Some(Message::Draft { start_ms, text, .. }) => {
                    let start = start_ms.map_or(self.covered, |ms| ms * FRAMES_PER_MS);
                    out.draft = Some((out.origin().ms(start), text));
                }
                Some(Message::Sentence(sentence)) => {
                    out.draft = None;
                    // 晚到的前一句照样留下，时间不往回走。
                    let start_ms = sentence.start_ms.max(self.covered / FRAMES_PER_MS);
                    let frames =
                        [start_ms, sentence.end_ms.max(start_ms)].map(|ms| ms * FRAMES_PER_MS);
                    self.covered = frames[1];
                    out.add(
                        Piece {
                            frames,
                            cut: [None, None],
                            speech: vec![],
                        },
                        Raw {
                            utterances: vec![relative(sentence, start_ms)],
                            ..Raw::default()
                        },
                    );
                }
                Some(Message::Used(used)) => self.wire.meter.used(used),
                Some(Message::Done) => {
                    self.done = true;
                    self.wire.meter.done();
                }
                Some(Message::Piece { .. }) => {}
            }
        }
        Ok(())
    }

    fn transmit(&mut self, turn: &Turn) -> Result<(), Stop> {
        // 没有可发的也要续预占，收尾时才不用。
        if self.queue.is_empty() && turn.mode != Mode::Run
            || !allowed(self.wire.meter.check(turn.lock))?
        {
            return Ok(());
        }
        let minute = MINUTE * SECOND;
        let mut at = 0;
        let result = loop {
            if at == self.queue.len() {
                break Ok(());
            }
            let next = (self.sent / minute + 1) * minute;
            if self.begun * minute <= self.sent {
                let seconds = |frames: Frame| frames as f64 / SECOND as f64;
                let estimate = seconds(minute.min(self.longest - self.sent)).ceil();
                let rest = seconds(self.longest.saturating_sub(next)).ceil();
                let meter = &mut self.wire.meter;
                match allowed(meter.begin(self.begun, estimate, estimate, rest, turn.lock)) {
                    Ok(true) => self.begun += 1,
                    Ok(false) => break Ok(()),
                    Err(e) => break Err(e),
                }
            }
            if !turn.sending() {
                break Ok(());
            }
            let n = BLOCK
                .min(self.queue.len() - at)
                .min((next - self.sent) as usize);
            match self.wire.live.send(&self.queue[at..at + n]) {
                Ok(false) => break Ok(()),
                Ok(true) => {
                    self.wire.meter.sent();
                    self.sent += n as Frame;
                    at += n;
                }
                Err(e) => {
                    // 断在半路，发没发出去说不准：估值留着。
                    self.wire.meter.sent();
                    break Err(e.into());
                }
            }
        };
        self.queue.drain(..at);
        result
    }
}

impl Lane for Bailian {
    fn queued(&self) -> usize {
        self.queue.len()
    }

    fn accept(&mut self, pcm: &[i16]) {
        self.queue.extend_from_slice(pcm);
        self.splitter.push(pcm);
    }

    fn step(&mut self, turn: &Turn, out: &mut Output) -> Result<Step, Stop> {
        while let Some(slice) = self.splitter.next() {
            self.note(slice);
        }
        let covered = self.covered;
        self.heard.retain(|v| v.spoken[1] > covered);
        self.receive(out)?;
        self.wire.meter.write(turn.lock);
        if turn.sending() {
            self.transmit(turn)?;
        }
        if turn.mode != Mode::Run
            && !self.told
            && !self.done
            && (turn.mode == Mode::Collect || self.queue.is_empty())
        {
            self.told = self.wire.live.finish()?;
        }
        Ok(if self.done { Step::Done } else { Step::Waiting })
    }

    fn close(&mut self, until: Duration, out: &mut Output) {
        while let Some(slice) = self.splitter.finish() {
            self.note(slice);
        }
        // 服务说做完了，发出去的就都听过了；没出字的是它认为没有话。
        let heard = if self.done { self.sent } else { self.covered };
        for Voiced { padded, spoken } in &self.heard {
            // 定稿盖住了前面的，比句尾多出一点不算漏；一点没盖住的、没发出去的，再短也算。
            let partly = heard > spoken[0] && spoken[1] <= self.sent;
            let rest = spoken[1].saturating_sub(heard.max(spoken[0]));
            if rest > if partly { TAIL } else { 0 } {
                out.gap([padded[0].max(heard), padded[1]]);
            }
        }
        self.wire.close(until);
    }

    fn usage(&self) -> Option<engine_core::call::Usage> {
        Some(self.wire.meter.usage())
    }
}

/// 句子的时间从会话开头算，`Raw` 要从片头 `start` 算。
fn relative(mut u: Utterance, start: u64) -> Utterance {
    for word in &mut u.words {
        word.start_ms = word.start_ms.saturating_sub(start);
        word.end_ms = word.end_ms.map(|ms| ms.saturating_sub(start));
    }
    u.start_ms = 0;
    u.end_ms = u.end_ms.saturating_sub(start);
    u
}

/// 提交了、在等结果的一片。
struct Waiting {
    commit: u64,
    piece: Piece,
    since: Duration,
    draft: String,
    /// 有回音了；里面是 `None` 就是没认出来。
    answer: Option<Option<Raw>>,
}

pub(super) struct OpenAi {
    wire: Wire,
    splitter: Splitter,
    time: Time,
    longest: Frame,
    drafts: bool,
    /// 收好了、还没发完的一片。它发完之前不再往下切，新来的音频在 `splitter` 里排着。
    closed: Option<Slice>,
    /// 正在发的这片发到哪了；`None` 是还没开始。
    sent: Option<Frame>,
    /// 正在发的是第几次提交，和它提前来的临时文字。
    commit: u64,
    draft: String,
    waiting: VecDeque<Waiting>,
    failures: u32,
}

impl OpenAi {
    pub fn new(
        live: Box<dyn Live>,
        meter: Meter,
        longest: Frame,
        drafts: bool,
        time: Time,
    ) -> Self {
        Self {
            wire: Wire::new(live, meter, time.clone()),
            splitter: Splitter::new(Limits::DEFAULT),
            time,
            longest,
            drafts,
            closed: None,
            sent: None,
            commit: 0,
            draft: String::new(),
            waiting: VecDeque::new(),
            failures: 0,
        }
    }

    fn receive(&mut self, out: &mut Output) -> Result<(), Stop> {
        let mut fault = None;
        let mut fresh = false;
        loop {
            match self.wire.live.poll() {
                Ok(None) => break,
                Ok(Some(Message::Draft { commit, text, .. })) => {
                    fresh = true;
                    match self.waiting.iter_mut().find(|w| Some(w.commit) == commit) {
                        Some(w) => w.draft = text,
                        None if commit == Some(self.commit) => self.draft = text,
                        None => {}
                    }
                }
                Ok(Some(Message::Piece {
                    commit,
                    text,
                    language,
                    seconds,
                })) => {
                    fresh = true;
                    // 等过了头的也照样结清，字已经接不回原处，那一段留在 gaps 里。
                    if let Some(seconds) = seconds {
                        self.wire.meter.receipt(commit, seconds);
                    }
                    if let Some(w) = self.waiting.iter_mut().find(|w| w.commit == commit)
                        && w.answer.is_none()
                    {
                        let end_ms = (w.piece.frames[1] - w.piece.frames[0]) / FRAMES_PER_MS;
                        w.answer = Some(text.map(|text| Raw {
                            utterances: vec![Utterance {
                                end_ms,
                                text,
                                ..Utterance::default()
                            }],
                            language,
                            usage: None,
                        }));
                    }
                }
                Ok(Some(_)) => {}
                Err(e) => {
                    fault = Some(e);
                    break;
                }
            }
        }
        // 先把收到的交出去，再报断线。
        let now = self.time.now();
        while let Some(front) = self.waiting.front()
            && (front.answer.is_some() || now.saturating_sub(front.since) >= ANSWER)
        {
            fresh = true;
            let w = self.waiting.pop_front().expect("看过队首");
            // 咳一声也会回空白：服务是好的，不算失败。
            if matches!(w.answer, Some(Some(_))) {
                self.failures = 0;
            } else {
                self.failures += 1;
            }
            out.settle(w.piece, w.answer.flatten());
            if self.failures == FAILURES {
                return Err(Stop::End(End::Failed(Error::Cloud(CloudError::new(
                    Kind::Service,
                    "OpenAI 连着三片没有结果",
                )))));
            }
        }
        if fresh && self.drafts {
            out.draft = Some(self.preview(out));
        }
        fault.map_or(Ok(()), |e| Err(e.into()))
    }

    /// 还没定的几片按先后接起来；前面的还没出字，后面的也先不给。
    fn preview(&self, out: &Output) -> (u64, String) {
        let text = |text: String, piece: &Piece| {
            let raw = Raw {
                utterances: vec![Utterance {
                    text,
                    ..Utterance::default()
                }],
                ..Raw::default()
            };
            (piece.clone(), raw)
        };
        let mut drafts: Vec<_> = self
            .waiting
            .iter()
            .map(|w| match &w.answer {
                Some(answer) => (w.piece.clone(), answer.clone().unwrap_or_default()),
                None => text(w.draft.clone(), &w.piece),
            })
            .collect();
        let current = self.closed.as_ref().map(|s| s.piece.clone());
        if let Some(piece) = current.or_else(|| self.splitter.draft().map(|d| d.0)) {
            drafts.push(text(self.draft.clone(), &piece));
        }
        let ready = drafts
            .iter()
            .position(|(_, raw)| raw.utterances.iter().all(|u| u.text.trim().is_empty()))
            .unwrap_or(drafts.len());
        drafts.truncate(ready);
        out.preview(drafts)
    }

    /// 能发的都发了；交回收好的、开着的是不是都提交完了。
    fn transmit(&mut self, turn: &Turn) -> Result<bool, Stop> {
        if !allowed(self.wire.meter.check(turn.lock))? {
            return Ok(false);
        }
        loop {
            if self.closed.is_none() {
                self.closed = self.splitter.next();
                if self.closed.is_none() && turn.mode == Mode::Flush {
                    self.closed = self.splitter.finish();
                }
            }
            let [start, ready] = match &self.closed {
                Some(slice) => slice.piece.frames,
                None => match self.splitter.open() {
                    Some(open) => open,
                    None => return Ok(true),
                },
            };
            let mut at = match self.sent {
                Some(at) => at,
                None => {
                    if self.waiting.len() >= IN_FLIGHT {
                        return Ok(false);
                    }
                    let rest = self.longest.saturating_sub(start).div_ceil(SECOND);
                    let estimate = rest.min(Limits::DEFAULT.max / 1000) as f64;
                    let meter = &mut self.wire.meter;
                    let begun = meter.begin(self.commit, estimate, 0.0, rest as f64, turn.lock);
                    if !allowed(begun)? {
                        return Ok(false);
                    }
                    self.sent = Some(start);
                    start
                }
            };
            while at < ready {
                let to = ready.min(at + BLOCK as Frame);
                let pcm = match &self.closed {
                    Some(slice) => &slice.pcm[(at - start) as usize..(to - start) as usize],
                    None => self.splitter.audio(at, to),
                };
                if !turn.sending() {
                    return Ok(false);
                }
                let sent = self.wire.live.send(pcm);
                if sent != Ok(false) {
                    self.wire.meter.sent();
                }
                if !sent? {
                    return Ok(false);
                }
                at = to;
                self.sent = Some(at);
            }
            if self.closed.is_none() || !turn.sending() || !self.wire.live.commit()? {
                return Ok(false);
            }
            let slice = self.closed.take().expect("上面看过");
            let seconds = (slice.piece.frames[1] - start) as f64 / SECOND as f64;
            self.wire.meter.committed(self.commit, seconds);
            self.waiting.push_back(Waiting {
                commit: self.commit,
                piece: slice.piece,
                since: self.time.now(),
                draft: std::mem::take(&mut self.draft),
                answer: None,
            });
            self.commit += 1;
            self.sent = None;
        }
    }
}

impl Lane for OpenAi {
    fn queued(&self) -> usize {
        self.splitter.queued()
    }

    fn accept(&mut self, pcm: &[i16]) {
        self.splitter.push(pcm);
    }

    fn step(&mut self, turn: &Turn, out: &mut Output) -> Result<Step, Stop> {
        self.receive(out)?;
        self.wire.meter.write(turn.lock);
        let sent = turn.sending() && self.transmit(turn)?;
        let over = turn.mode == Mode::Collect || turn.mode == Mode::Flush && sent;
        Ok(if over && self.waiting.is_empty() {
            Step::Done
        } else {
            Step::Waiting
        })
    }

    fn close(&mut self, until: Duration, out: &mut Output) {
        while let Some(w) = self.waiting.pop_front() {
            out.settle(w.piece, w.answer.flatten());
        }
        if let Some(slice) = self.closed.take() {
            out.miss(slice.piece);
        }
        while let Some(slice) = self.splitter.finish() {
            out.miss(slice.piece);
        }
        self.wire.close(until);
    }

    fn usage(&self) -> Option<engine_core::call::Usage> {
        Some(self.wire.meter.usage())
    }
}
