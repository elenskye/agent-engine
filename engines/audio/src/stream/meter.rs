//! 花钱：报价、预占、一笔笔先记估值再发、按服务报的结清（`core/docs/design.md` §9「长任务的花钱」）。

use std::{
    io,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use engine_core::{
    call::{Prices, Quote, Usage},
    spend::{Book, Entry, Hold, HoldError, HoldState},
};

use super::{Cloud, OpenAiModel, Service, StartError, Time, live::Used};
use crate::{Error, cloud::Region};

/// 百炼多少秒音频记一笔。
pub(super) const MINUTE: u64 = 60;
/// 预占至少这么久续一次；它 15 分钟过期。
const RENEW: Duration = Duration::from_secs(5 * 60);
/// 账本一直锁着：一共等了这么久还记不上，就当续不上。
const PATIENCE: Duration = Duration::from_secs(10);
/// 百炼一秒音频最多多少个输入、输出 token。
const TOKENS: [f64; 2] = [20.0, 10.0];

const INPUT: &str = "realtime-input-token";
const OUTPUT: &str = "realtime-output-token";

#[derive(Clone, Debug)]
struct Rate {
    service: &'static str,
    unit: &'static str,
    /// 一秒音频最多多少美元。
    second: f64,
    /// 百炼按 token 收：输入、输出各多少美元。
    tokens: [f64; 2],
    /// 计费的秒数最多是录音的几倍：OpenAI 每片往上取整到秒，强切的重叠要重发。
    margin: f64,
}

/// 实时服务的单价（2026-12 两家官网的价）。百炼的秒价由 token 单价算，另写了更高的就用写的。
fn rate(service: Service, prices: &Prices) -> Rate {
    let (service, unit, second, tokens, margin) = match service {
        Service::Bailian(region) => {
            let tokens = match region {
                Region::Beijing => [0.8333e-6, 0.625e-6],
                Region::Singapore => [0.9418e-6, 0.7089e-6],
            };
            ("bailian", "second-realtime", 0.0, tokens, 1.0)
        }
        Service::OpenAi(OpenAiModel::Transcribe) => {
            ("openai", "second-realtime", 0.000_075, [0.0; 2], 1.25)
        }
        Service::OpenAi(OpenAiModel::Live) => {
            ("openai", "second-live", 0.000_283_333, [0.0; 2], 1.25)
        }
    };
    let price = |unit, default| prices.get(service, unit).unwrap_or(default);
    let tokens = [price(INPUT, tokens[0]), price(OUTPUT, tokens[1])];
    Rate {
        service,
        unit,
        second: price(unit, second).max(tokens[0] * TOKENS[0] + tokens[1] * TOKENS[1]),
        tokens,
        margin,
    }
}

/// 录满 `longest` 最多花多少，开始前给用户看。
pub fn quote(service: Service, longest: Duration, prices: &Prices) -> Quote {
    let rate = rate(service, prices);
    let units = longest.as_millis().div_ceil(1000) as f64 * rate.margin;
    Quote {
        service: rate.service.into(),
        unit: rate.unit.into(),
        units,
        usd: units * rate.second,
    }
}

/// 记了估值、账本里还没结清的一笔。
struct Open {
    /// 百炼是第几分钟，OpenAI 是第几次提交。
    key: u64,
    id: String,
    /// 账本里记的估值。
    units: f64,
    /// 这一笔最多会收多少秒；OpenAI 提交了才算进来。
    bound: f64,
    sent: bool,
    /// 实际的秒数和钱，知道了、还没写进账本。
    paid: Option<[f64; 2]>,
}

/// `until` 都是 [`Time::now`] 那个钟上的时刻，等账本的锁不超过它。
pub(super) struct Meter {
    book: Book,
    hold: Option<Hold>,
    app: String,
    time: Time,
    rate: Rate,
    quote: Quote,
    id: String,
    open: Vec<Open>,
    /// 写进账本的实际秒数和钱。
    settled: [f64; 2],
    /// 百炼报过的最大累计值；`covered` 是最近一次报得齐全的到第几秒。
    seconds: f64,
    tokens: [u64; 2],
    covered: f64,
    covered_usd: f64,
    /// 百炼最近一次报的齐不齐全。
    complete: bool,
    renewed: SystemTime,
    /// 等锁白等了多久，等到了就清零。
    waited: Duration,
}

impl Meter {
    /// 过门槛、预占；要问就交回 `Ask`，这时什么都还没发。
    pub fn start(cloud: &Cloud, longest: Duration, time: Time) -> Result<Self, StartError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let quote = quote(cloud.service, longest, &cloud.prices);
        let rate = rate(cloud.service, &cloud.prices);
        let book = cloud.ledger.book("audio", rate.service);
        let now = time.wall();
        let hold = match book.hold_at(quote.usd, cloud.approved, now) {
            Ok(hold) => hold,
            Err(why) => return Err(StartError::Ask { quote, why }),
        };
        if hold.state() == HoldState::Failed {
            return Err(StartError::Failed(Error::Internal("记不了账".into())));
        }
        Ok(Self {
            book,
            hold: Some(hold),
            app: cloud.app.clone(),
            rate,
            quote,
            id: format!(
                "stream-{}-{:x}-{}",
                std::process::id(),
                now.duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ),
            open: vec![],
            settled: [0.0; 2],
            seconds: 0.0,
            tokens: [0; 2],
            covered: 0.0,
            covered_usd: 0.0,
            complete: false,
            renewed: now,
            waited: Duration::ZERO,
            time,
        })
    }

    /// 发音频之前都要过：没超报价，预占也没过期。隔了很久才来的，先在这里续上。
    pub fn check(&mut self, until: Duration) -> Result<(), Denied> {
        // 已知的，加上还没被服务报到的那些秒的估值。
        let [seconds, usd] = self.known();
        let bound: f64 = self
            .open
            .iter()
            .filter(|o| o.paid.is_none())
            .map(|o| o.bound)
            .sum();
        let rest = (bound - (self.covered - seconds).max(0.0)).max(0.0);
        let most = usd.max(self.covered_usd) + rest * self.rate.second;
        // 报得不齐的那次说不清是哪几秒的，不和估值相加。
        if most.max(self.cost()) > self.quote.usd + 1e-6 {
            return Err(Denied::Refused);
        }
        let now = self.time.wall();
        // 时钟往回拨了也当作该续了。
        if now
            .duration_since(self.renewed)
            .map_or(true, |d| d >= RENEW)
        {
            self.hold(until, |hold, wait| hold.renew_within(now, wait))?;
            self.renewed = now;
        }
        Ok(())
    }

    /// 新的一笔：先记估值，再把预占减到还没录的 `left` 秒的钱。哪一步不成都不许发；`Busy` 的原样再调一次。
    pub fn begin(
        &mut self,
        key: u64,
        estimate: f64,
        bound: f64,
        left: f64,
        until: Duration,
    ) -> Result<(), Denied> {
        self.check(until)?;
        let now = self.time.wall();
        if self.open.last().is_none_or(|o| o.key != key) {
            let id = format!("{}-{key}", self.id);
            let entry = self.entry(estimate, estimate * self.rate.second, now);
            let wait = self.left(until);
            let begun = self.book.begin_request_within(&id, &entry, wait);
            self.locked(begun, wait)?;
            self.open.push(Open {
                key,
                id,
                units: estimate,
                bound,
                sent: false,
                paid: None,
            });
        }
        let rest = (left * self.rate.margin * self.rate.second).min(self.quote.usd);
        self.hold(until, |hold, wait| hold.settle_within(rest, now, wait))?;
        self.renewed = now;
        Ok(())
    }

    /// 最后开的那一笔真的发了音频。
    pub fn sent(&mut self) {
        if let Some(open) = self.open.last_mut() {
            open.sent = true;
        }
    }

    /// 提交了：这一笔最多收多少秒。
    pub fn committed(&mut self, key: u64, seconds: f64) {
        if let Some(open) = self.open.iter_mut().find(|o| o.key == key) {
            open.bound = seconds.ceil();
        }
    }

    /// OpenAI 一次提交的回执。
    pub fn receipt(&mut self, key: u64, seconds: f64) {
        if !seconds.is_finite() || seconds < 0.0 {
            return;
        }
        let usd = seconds * self.rate.second;
        if let Some(open) = self.open.iter_mut().find(|o| o.key == key) {
            open.paid.get_or_insert([seconds, usd]);
        }
    }

    /// 百炼报的累计用量：各项只增不减，变小、缺了就是不可信，那一次不拿来结清。
    pub fn used(&mut self, used: Used) {
        let seconds = used.seconds.filter(|s| s.is_finite());
        self.complete = seconds.is_some_and(|s| s >= self.seconds)
            && (0..2).all(|i| used.tokens[i].is_some_and(|n| n >= self.tokens[i]));
        self.seconds = self.seconds.max(seconds.unwrap_or_default());
        for (most, n) in self.tokens.iter_mut().zip(used.tokens) {
            *most = (*most).max(n.unwrap_or_default());
        }
        if self.complete {
            self.covered = self.seconds;
            self.covered_usd = self.cost();
            self.share(false);
        }
    }

    /// 百炼说做完了：最后一次报得齐全就全结清，不齐全的留着估值。
    pub fn done(&mut self) {
        if self.complete {
            self.share(true);
        }
    }

    /// 把累计值里还没分的，按秒数分给盖满了的分钟。最新的一笔等到 `last`：收尾还会多出几个 token。
    fn share(&mut self, last: bool) {
        let mut unpaid = self.open.iter().filter(|o| o.paid.is_none()).count();
        while unpaid > 0 {
            let [seconds, usd] = self.known();
            let seconds = (self.seconds - seconds).max(0.0);
            let usd = (self.cost() - usd).max(0.0);
            let minute = MINUTE as f64;
            let open = self.open.iter_mut().find(|o| o.paid.is_none());
            let open = open.expect("上面数过");
            let part = if unpaid > 1 && (open.key + 1) as f64 * minute <= self.seconds {
                minute / seconds
            } else if last {
                1.0
            } else {
                return;
            };
            open.paid = Some([seconds * part, usd * part]);
            unpaid -= 1;
        }
    }

    /// 把知道实际数的几笔写进账本；等不到锁、写不进去的留着估值，下次再写。
    pub fn write(&mut self, until: Duration) {
        while let Some(i) = self.open.iter().position(|o| o.paid.is_some()) {
            let [units, usd] = self.open[i].paid.expect("上面看过");
            let entry = self.entry(units, usd, self.time.wall());
            if !self.finish(i, Some(&entry), until) {
                return;
            }
            self.settled[0] += units;
            self.settled[1] += usd;
        }
    }

    /// 收场：能结的结清，估值记了、音频却一点没发出去的撤掉，放开预占。
    pub fn close(&mut self, until: Duration) {
        self.write(until);
        while let Some(i) = self.open.iter().position(|o| !o.sent)
            && self.finish(i, None, until)
        {}
        if let Some(hold) = self.hold.take() {
            hold.release_within(self.left(until));
        }
    }

    /// 到现在花了多少；账本里没结清的按那里的估值算。
    pub fn usage(&self) -> Usage {
        let open: f64 = self.open.iter().map(|o| o.units).sum();
        let [units, usd] = self.settled;
        Usage {
            service: self.rate.service.into(),
            unit: self.rate.unit.into(),
            units: units + open,
            usd: usd + open * self.rate.second,
            estimated: !self.open.is_empty(),
        }
    }

    /// 不等锁：预占留着，15 分钟后自己过期。
    pub fn abandon(&mut self) {
        std::mem::forget(self.hold.take());
        self.open.clear();
    }

    /// 知道实际数的一共多少秒、多少钱，写没写进账本都算。
    fn known(&self) -> [f64; 2] {
        let paid = self.open.iter().filter_map(|o| o.paid);
        paid.fold(self.settled, |sum, p| [sum[0] + p[0], sum[1] + p[1]])
    }

    /// 百炼报过的 token 一共多少钱。
    fn cost(&self) -> f64 {
        self.tokens[0] as f64 * self.rate.tokens[0] + self.tokens[1] as f64 * self.rate.tokens[1]
    }

    fn left(&self, until: Duration) -> Duration {
        until.saturating_sub(self.time.now())
    }

    fn hold(
        &mut self,
        until: Duration,
        act: impl FnOnce(&mut Hold, Duration) -> Result<(), HoldError>,
    ) -> Result<(), Denied> {
        let wait = self.left(until);
        let result = match self.hold.as_mut().map(|hold| act(hold, wait)) {
            None | Some(Ok(())) => Ok(()),
            Some(Err(HoldError::Io(e))) => Err(e),
            Some(Err(HoldError::Ask(_))) => return Err(Denied::Refused),
        };
        self.locked(result, wait)
    }

    /// 一次要锁的操作的结果。
    fn locked(&mut self, result: io::Result<()>, wait: Duration) -> Result<(), Denied> {
        match result {
            Ok(()) => {
                self.waited = Duration::ZERO;
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.waited += wait;
                Err(if self.waited < PATIENCE {
                    Denied::Busy
                } else {
                    Denied::Refused
                })
            }
            Err(_) => Err(Denied::Refused),
        }
    }

    /// 结清或撤掉第 `i` 笔；没写成就原样留着，宁可多记。
    fn finish(&mut self, i: usize, actual: Option<&Entry>, until: Duration) -> bool {
        let wait = self.left(until);
        let id = &self.open[i].id;
        let result = self.book.finish_request_within(id, actual, wait);
        let written = self.locked(result.map(drop), wait).is_ok();
        if written {
            self.open.remove(i);
        }
        written
    }

    fn entry(&self, units: f64, usd: f64, now: SystemTime) -> Entry {
        let usage = Usage {
            service: self.rate.service.into(),
            unit: self.rate.unit.into(),
            units,
            usd,
            estimated: false,
        };
        let mut entry = Entry::of(&self.app, &usage);
        entry.at = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        entry
    }
}

/// 为什么现在不能发。
#[derive(Debug)]
pub(super) enum Denied {
    /// 账本正被别人锁着：过一会儿再试。
    Busy,
    /// 超了报价，或预占续不上。
    Refused,
}
