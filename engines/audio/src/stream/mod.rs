//! 流式转写：推 16 kHz 单声道 PCM，取回逐句文字（`docs/design.md` §9）。只在 Rust 库，不进命令行。
//!
//! 同步，没有后台线程：[`Session::poll`] 除了交事件还负责收发、认字、查期限、续预占，要一直调。

mod assemble;
mod bailian;
#[cfg(any(test, feature = "samples"))]
pub mod fake;
mod live;
mod local;
mod meter;
mod openai;
#[cfg(test)]
mod probe;
mod remote;
mod resample;
mod socket;
mod split;
#[cfg(test)]
mod tests;

use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use engine_core::{
    Cancel,
    call::{Prices, Quote, Usage, Zeroizing},
    spend::{Ledger, Why},
};

use crate::{
    Error,
    backend::{Backend, Raw},
    cloud::Region,
    job::{Clock, SystemClock},
    plan::Piece,
    time::{Frame, Origin, RATE},
    transcript::{Precision, Segment},
};
use assemble::Assembler;
use live::Live;
use meter::Meter;

pub use meter::quote;

#[derive(Clone, Debug)]
pub struct Options {
    /// `zh`、`en`；`None` 是让后端自己认。
    pub language: Option<String>,
    /// 最长录多久：照它报价、预占，推满就不再收。
    pub longest: Duration,
    /// 第一帧在原时间线上的位置；断线后另开一个会话时接着算。
    pub start_ms: u64,
    /// 要不要边说边出的临时文字。
    pub drafts: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            language: None,
            longest: Duration::from_secs(3 * 3600),
            start_ms: 0,
            drafts: true,
        }
    }
}

/// 云端的哪一家。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    /// `qwen-audio-3.1-asr-flash-streaming`。
    Bailian(Region),
    OpenAi(OpenAiModel),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenAiModel {
    /// `gpt-transcribe`：说完一片才出字。
    #[default]
    Transcribe,
    /// `gpt-live-transcribe`：边说边出临时文字，贵近四倍。
    Live,
}

/// 云端会话要交的东西。
pub struct Cloud {
    pub service: Service,
    pub key: Zeroizing<String>,
    pub ledger: Ledger,
    /// 记账用的名字。
    pub app: String,
    pub prices: Prices,
    /// 用户已经为这次报价点过头。
    pub approved: bool,
}

#[derive(Debug)]
pub enum StartError {
    /// 要先问用户；一个字节都没发。同意后带 `approved` 再开。
    Ask {
        quote: Quote,
        why: Why,
    },
    Failed(Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushError {
    /// 积着的太多，这一块一个样本都没收：先 `poll`，再原样重推。
    Backpressure,
    /// 会话已经停了：调 [`Session::finish`]。
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Poll {
    /// 还没定的文字，从最后一段定稿之后到现在；换掉上一次的，空的就是收起来。
    Draft { start_ms: u64, text: String },
    /// 定了的一段，每段只交一次，段号从 1 递增。
    Final(Segment),
    /// 现在没有。
    Pending,
    /// 会话停了、事件也交完了：调 [`Session::finish`] 看原因。
    Ended,
}

/// 会话怎么停的。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Completed,
    /// 到了 `longest`，或预占续不上。
    Limit,
    Disconnected,
    /// 收尾时没等齐。
    Timeout,
    Cancelled,
    Failed(Error),
}

#[derive(Clone, Debug)]
pub struct Finished {
    /// 全部定稿，`poll` 取没取过都在。
    pub segments: Vec<Segment>,
    /// 有人说话、却没拿到文字的时间段（毫秒，原时间线），按先后排。
    pub gaps: Vec<[u64; 2]>,
    /// 收下的音频到原时间线的哪里为止；接着录就另开一个，`start_ms` 填它，音频也从这里起重推。
    pub end_ms: u64,
    pub end: End,
    /// 云端会话的用量；本机是 `None`。
    pub usage: Option<Usage>,
    pub language: Option<String>,
}

/// 还没处理的音频最多积多久；一次 `push` 也不能超过它。
const QUEUE: usize = 10 * RATE as usize;
/// 走一步，等账本的锁一共最多多久；等不到下一步再试。
const LOCK: Duration = Duration::from_millis(200);
/// 收尾最多等多久；取消了只等已经付过钱的结果。
const DRAIN: Duration = Duration::from_secs(10);
const CANCELLED: Duration = Duration::from_secs(2);
/// 墙上时间比 `longest` 最多多出这么久。
const GRACE: Duration = Duration::from_secs(30);
const CONNECT: Duration = Duration::from_secs(10);
/// OpenAI 一次会话最长 60 分钟，留出收尾。
const OPENAI_LONGEST: Duration = Duration::from_secs(55 * 60);

/// 一场流式转写。丢掉它就是断开；要拿全定稿和用量就调 [`Session::finish`]。在哪个线程开的就在哪个线程用。
pub struct Session {
    lane: Box<dyn Lane>,
    out: Output,
    phase: Phase,
    cancel: Cancel,
    time: Time,
    started: Duration,
    longest: Duration,
    /// 一共收了多少、最多收多少。
    pushed: Frame,
    most: Frame,
    /// `segments` 里交到第几段了。
    cursor: usize,
    drafts: bool,
    /// 上次交出去的临时文字。
    shown: (u64, String),
}

enum Phase {
    Running,
    Draining {
        end: End,
        mode: Mode,
        patience: Duration,
        /// 从收尾的第一步开始算，不从停收的那一刻：调用方可能隔一阵才来。
        until: Option<Duration>,
    },
    Stopped(End),
}

/// 一条路（本机、百炼、OpenAI）怎么处理推进来的音频。
trait Lane {
    /// 积着没处理的有几帧。
    fn queued(&self) -> usize;
    fn accept(&mut self, pcm: &[i16]);
    /// 往前走一步，不久等。
    fn step(&mut self, turn: &Turn, out: &mut Output) -> Result<Step, Stop>;
    /// 停了：断开，把没拿到文字的记进 `out`；等账本的锁不超过 `until`。
    fn close(&mut self, until: Duration, out: &mut Output);
    fn usage(&self) -> Option<Usage> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Run,
    /// 不会再有新音频：把积着的做完。
    Flush,
    /// 一点都不再发，只收已经付了钱的。
    Collect,
}

/// 这一步怎么走。
struct Turn<'a> {
    mode: Mode,
    /// 等账本的锁不超过这时。
    lock: Duration,
    /// 收尾的期限。
    until: Option<Duration>,
    time: &'a Time,
    cancel: &'a Cancel,
}

impl Turn<'_> {
    /// 还能不能发音频。等锁会用掉时间，每次发之前都要看。
    fn sending(&self) -> bool {
        self.mode != Mode::Collect
            && !self.cancel.is_cancelled()
            && self.until.is_none_or(|until| self.time.now() < until)
    }
}

enum Step {
    /// 还有事做，马上再调。
    Busy,
    Waiting,
    /// 收尾做完了。
    Done,
}

enum Stop {
    /// 不能再花钱了。
    Limit,
    End(End),
}

#[derive(Clone)]
struct Time {
    clock: Arc<dyn Clock>,
    /// 测试里时钟从哪天几点起；`None` 用系统的。
    epoch: Option<SystemTime>,
}

impl Time {
    fn system() -> Self {
        Self {
            clock: Arc::new(SystemClock::default()),
            epoch: None,
        }
    }

    fn now(&self) -> Duration {
        self.clock.now()
    }

    /// 账本用的时间；电脑睡过去的那段也算，`now` 不算。
    fn wall(&self) -> SystemTime {
        self.epoch.map_or_else(SystemTime::now, |t| t + self.now())
    }
}

/// 到现在为止的成果。
struct Output {
    assembler: Assembler,
    segments: Vec<Segment>,
    gaps: Vec<[u64; 2]>,
    draft: Option<(u64, String)>,
    languages: Vec<(String, u32)>,
}

impl Output {
    fn new(precision: Precision, start_ms: u64) -> Self {
        Self {
            assembler: Assembler::new(precision, start_ms),
            segments: vec![],
            gaps: vec![],
            draft: None,
            languages: vec![],
        }
    }

    fn origin(&self) -> Origin {
        self.assembler.origin()
    }

    fn add(&mut self, piece: Piece, raw: Raw) {
        if let Some(language) = &raw.language {
            match self.languages.iter_mut().find(|(l, _)| l == language) {
                Some((_, n)) => *n += 1,
                None => self.languages.push((language.clone(), 1)),
            }
        }
        self.segments.extend(self.assembler.add(piece, raw));
    }

    /// 一片有结果了。没认出来的、回空白的都记进 `gaps`：可能只是咳一声，要不要管由调用方定。
    fn settle(&mut self, piece: Piece, raw: Option<Raw>) {
        let blank = |raw: &Raw| raw.utterances.iter().all(|u| u.text.trim().is_empty());
        match raw.filter(|raw| !blank(raw)) {
            Some(raw) => self.add(piece, raw),
            None => self.miss(piece),
        }
    }

    /// 这片没拿到文字：记下来，照样占住位置，前后的接缝才对得上。
    fn miss(&mut self, piece: Piece) {
        self.gap([
            piece.cut[0].unwrap_or(piece.frames[0]),
            piece.cut[1].unwrap_or(piece.frames[1]),
        ]);
        self.segments
            .extend(self.assembler.add(piece, Raw::default()));
    }

    fn gap(&mut self, frames: [Frame; 2]) {
        let [start, end] = frames.map(|f| self.origin().ms(f));
        match self.gaps.last_mut() {
            Some(last) if start <= last[1] => last[1] = last[1].max(end),
            _ => self.gaps.push([start, end]),
        }
    }

    fn preview(&self, drafts: Vec<(Piece, Raw)>) -> (u64, String) {
        self.assembler.preview(drafts)
    }
}

impl Session {
    /// 本机。开会话时就把模型载进来，约一两秒。
    pub fn local(
        backend: Box<dyn Backend>,
        options: Options,
        cancel: Cancel,
    ) -> Result<Self, Error> {
        Self::local_at(backend, options, cancel, Time::system())
    }

    /// 云端：先过花钱的门槛，再连。
    pub fn cloud(cloud: Cloud, options: Options, cancel: Cancel) -> Result<Self, StartError> {
        let language = options.language.clone();
        Self::cloud_at(cloud, options, cancel, Time::system(), |cloud| {
            connect(cloud.service, &cloud.key, language.as_deref(), CONNECT)
        })
    }

    /// 照脚本回话的云端会话，给调用方的测试用：不联网、不碰账本；太贵的照样先问。
    #[cfg(any(test, feature = "samples"))]
    pub fn simulated(
        mut cloud: Cloud,
        live: fake::FakeLive,
        options: Options,
        cancel: Cancel,
    ) -> Result<Self, StartError> {
        cloud.ledger = Ledger::Off;
        Self::cloud_at(cloud, options, cancel, Time::system(), |_| {
            Ok(Box::new(live))
        })
    }

    fn local_at(
        backend: Box<dyn Backend>,
        options: Options,
        cancel: Cancel,
        time: Time,
    ) -> Result<Self, Error> {
        cancel.check()?;
        let precision = backend.identity().precision;
        let lane = local::Local::new(
            backend,
            options.language.clone(),
            options.drafts,
            time.clone(),
        )?;
        Ok(Self::new(Box::new(lane), precision, options, cancel, time))
    }

    fn cloud_at(
        cloud: Cloud,
        options: Options,
        cancel: Cancel,
        time: Time,
        connect: impl FnOnce(&Cloud) -> Result<Box<dyn Live>, Error>,
    ) -> Result<Self, StartError> {
        cancel
            .check()
            .map_err(|e| StartError::Failed(Error::from(e)))?;
        if matches!(cloud.service, Service::OpenAi(_)) && options.longest > OPENAI_LONGEST {
            return Err(StartError::Failed(Error::TooLarge(
                "OpenAI 实时转写一次最长 55 分钟".into(),
            )));
        }
        let meter = Meter::start(&cloud, options.longest, time.clone())?;
        let live = connect(&cloud).map_err(StartError::Failed)?;
        let most = frames(options.longest);
        let (lane, precision): (Box<dyn Lane>, _) = match cloud.service {
            Service::Bailian(_) => (
                Box::new(remote::Bailian::new(live, meter, most, time.clone())),
                Precision::Sentence,
            ),
            Service::OpenAi(_) => (
                Box::new(remote::OpenAi::new(
                    live,
                    meter,
                    most,
                    options.drafts,
                    time.clone(),
                )),
                Precision::Segment,
            ),
        };
        Ok(Self::new(lane, precision, options, cancel, time))
    }

    fn new(
        lane: Box<dyn Lane>,
        precision: Precision,
        options: Options,
        cancel: Cancel,
        time: Time,
    ) -> Self {
        Self {
            lane,
            out: Output::new(precision, options.start_ms),
            phase: Phase::Running,
            cancel,
            started: time.now(),
            time,
            longest: options.longest,
            pushed: 0,
            most: frames(options.longest),
            cursor: 0,
            drafts: options.drafts,
            shown: (0, String::new()),
        }
    }

    /// 推一块 16 kHz 单声道音频，一块最多 10 秒。要一直推，静音也推；暂停就 [`Session::finish`]，恢复时另开。
    ///
    /// 到 `longest` 的那一块只收前面的部分，之后都报 [`PushError::Ended`]；没收的从 [`Finished::end_ms`] 起另推。
    pub fn push(&mut self, pcm: &[i16]) -> Result<(), PushError> {
        self.check();
        if !matches!(self.phase, Phase::Running) {
            return Err(PushError::Ended);
        }
        if self.lane.queued() + pcm.len() > QUEUE {
            return Err(PushError::Backpressure);
        }
        let n = pcm.len().min((self.most - self.pushed) as usize);
        self.lane.accept(&pcm[..n]);
        self.pushed += n as Frame;
        Ok(())
    }

    /// 往前走一步，交一件事。本机的一次最多认一片，会占住线程几百毫秒。
    pub fn poll(&mut self) -> Poll {
        self.step(false);
        if let Some(segment) = self.out.segments.get(self.cursor) {
            self.cursor += 1;
            return Poll::Final(segment.clone());
        }
        if self.drafts {
            let (start_ms, text) = self.out.draft.clone().unwrap_or_default();
            // 空的只为了收起上一次的，位置不要紧。
            if text != self.shown.1 || !text.is_empty() && start_ms != self.shown.0 {
                self.shown = (start_ms, text.clone());
                return Poll::Draft { start_ms, text };
            }
        }
        if matches!(self.phase, Phase::Stopped(_)) {
            Poll::Ended
        } else {
            Poll::Pending
        }
    }

    /// 收尾，最多等 10 秒，已经自己开始收尾的只等剩下的。不管怎么停的，已经定稿的和用量都在里面。
    pub fn finish(mut self) -> Finished {
        self.check();
        if matches!(self.phase, Phase::Running) {
            self.drain(End::Completed, Mode::Flush, DRAIN);
        }
        loop {
            let busy = self.step(true);
            if let Phase::Stopped(end) = &self.phase {
                let language = self
                    .out
                    .languages
                    .iter()
                    .max_by_key(|(_, n)| *n)
                    .map(|(l, _)| l.clone());
                return Finished {
                    segments: std::mem::take(&mut self.out.segments),
                    gaps: std::mem::take(&mut self.out.gaps),
                    end_ms: self.out.origin().ms(self.pushed),
                    end: end.clone(),
                    usage: self.lane.usage(),
                    language,
                };
            }
            if !busy {
                self.time.clock.sleep(Duration::from_millis(5));
            }
        }
    }

    /// 取消、期限。
    fn check(&mut self) {
        let cancelled = self.cancel.is_cancelled();
        match &self.phase {
            Phase::Stopped(_)
            | Phase::Draining {
                end: End::Cancelled,
                ..
            } => {}
            _ if cancelled => self.drain(End::Cancelled, Mode::Collect, CANCELLED),
            Phase::Running
                if self.pushed == self.most
                    || self.time.now().saturating_sub(self.started)
                        > self.longest.saturating_add(GRACE) =>
            {
                self.drain(End::Limit, Mode::Flush, DRAIN);
            }
            _ => {}
        }
    }

    fn drain(&mut self, end: End, mode: Mode, patience: Duration) {
        // 收尾收到一半才取消的，期限只会提前。
        let until = match self.phase {
            Phase::Draining { until, .. } => until.map(|u| u.min(self.time.now() + patience)),
            _ => None,
        };
        self.phase = Phase::Draining {
            end,
            mode,
            patience,
            until,
        };
    }

    /// 走一步；交回要不要马上再走。`last` 是调用方在等收场：结账可以等到收尾的期限，不然只等这一步的。
    fn step(&mut self, last: bool) -> bool {
        self.check();
        let now = self.time.now();
        let (mode, until) = match &mut self.phase {
            Phase::Stopped(_) => return false,
            Phase::Running => (Mode::Run, None),
            Phase::Draining {
                mode,
                patience,
                until,
                ..
            } => (*mode, Some(*until.get_or_insert(now + *patience))),
        };
        let lock = now + LOCK;
        let turn = Turn {
            mode,
            lock: until.map_or(lock, |until| until.min(lock)),
            until,
            time: &self.time,
            cancel: &self.cancel,
        };
        let close = if last {
            until.unwrap_or(lock)
        } else {
            turn.lock
        };
        let result = self.lane.step(&turn, &mut self.out);
        let draining = match &self.phase {
            Phase::Draining { end, .. } => Some(end.clone()),
            _ => None,
        };
        match (result, draining) {
            (Ok(Step::Done), Some(end)) => self.stop(end, close),
            // 没叫它停，服务自己说做完了。
            (Ok(Step::Done), None) => self.stop(End::Disconnected, close),
            (Ok(step), draining) => {
                if let Some(end) = draining
                    && until.is_some_and(|until| self.time.now() >= until)
                {
                    let end = match end {
                        End::Cancelled => End::Cancelled,
                        _ => End::Timeout,
                    };
                    self.stop(end, close);
                }
                return matches!(step, Step::Busy);
            }
            (Err(Stop::Limit), _) => {
                self.phase = Phase::Draining {
                    end: End::Limit,
                    mode: Mode::Collect,
                    patience: DRAIN,
                    until,
                };
            }
            (Err(Stop::End(_)), Some(End::Cancelled)) => self.stop(End::Cancelled, close),
            (Err(Stop::End(end)), _) => self.stop(end, close),
        }
        false
    }

    fn stop(&mut self, end: End, until: Duration) {
        self.lane.close(until, &mut self.out);
        let rest = self.out.assembler.flush();
        self.out.segments.extend(rest);
        self.out.draft = None;
        self.phase = Phase::Stopped(end);
    }
}

fn frames(d: Duration) -> Frame {
    (d.as_millis() * u128::from(RATE) / 1000).min(u128::from(Frame::MAX)) as Frame
}

/// 连上并等服务准备好，全部加起来不超过 `timeout`；之后都不阻塞。
fn connect(
    service: Service,
    key: &Zeroizing<String>,
    language: Option<&str>,
    timeout: Duration,
) -> Result<Box<dyn Live>, Error> {
    let deadline = Instant::now() + timeout;
    Ok(match service {
        Service::Bailian(region) => Box::new(bailian::connect(region, key, language, deadline)?),
        Service::OpenAi(model) => Box::new(openai::connect(model, key, language, deadline)?),
    })
}
