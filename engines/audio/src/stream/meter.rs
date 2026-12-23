//! 花钱：报价、预占、一笔笔先记估值再发、按服务报的结清（`core/docs/design.md` §9「长任务的花钱」）。

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use engine_core::{
    call::{Prices, Quote, Usage},
    spend::{Book, Entry, Hold, HoldState, Ledger},
};

use super::{Cloud, OpenAiModel, Service, StartError, Time, live::Used};
use crate::{Error, cloud::Region};

/// 百炼多少秒音频记一笔。
pub(super) const MINUTE: u64 = 60;
/// 预占至少这么久续一次；它 15 分钟过期。
const RENEW: Duration = Duration::from_secs(5 * 60);
/// OpenAI 每片往上取整到秒，强切的重叠要重发：报价时多算这么多。
const OPENAI_MARGIN: f64 = 1.25;

const INPUT: &str = "realtime-input-token";
const OUTPUT: &str = "realtime-output-token";

#[derive(Clone, Debug)]
struct Rate {
    service: &'static str,
    unit: &'static str,
    /// 一秒音频最多多少美元。
    second: f64,
    /// 按 token 计费的：输入、输出各多少美元。
    tokens: Option<[f64; 2]>,
}

/// 实时服务的单价（2026-12 两家官网的价）。百炼按 token 收，秒价是按每秒 20 个输入、10 个输出估的上界；
/// OpenAI 按提交的秒数收。
fn rate(service: Service, prices: &Prices) -> Rate {
    let (service, unit, second, tokens) = match service {
        Service::Bailian(Region::Beijing) => (
            "bailian",
            "second-realtime",
            0.000_023_0,
            Some([0.8333e-6, 0.625e-6]),
        ),
        Service::Bailian(Region::Singapore) => (
            "bailian",
            "second-realtime",
            0.000_026_0,
            Some([0.9418e-6, 0.7089e-6]),
        ),
        Service::OpenAi(OpenAiModel::Transcribe) => ("openai", "second-realtime", 0.000_075, None),
        Service::OpenAi(OpenAiModel::Live) => ("openai", "second-live", 0.000_283_333, None),
    };
    let price = |unit, default| prices.get(service, unit).unwrap_or(default);
    Rate {
        service,
        unit,
        second: price(unit, second),
        tokens: tokens.map(|[i, o]| [price(INPUT, i), price(OUTPUT, o)]),
    }
}

/// 录满 `longest` 最多花多少，开始前给用户看。
pub fn quote(service: Service, longest: Duration, prices: &Prices) -> Quote {
    let rate = rate(service, prices);
    let margin = match service {
        Service::Bailian(_) => 1.0,
        Service::OpenAi(_) => OPENAI_MARGIN,
    };
    let units = longest.as_millis().div_ceil(1000) as f64 * margin;
    Quote {
        service: rate.service.into(),
        unit: rate.unit.into(),
        units,
        usd: units * rate.second,
    }
}

/// 记了估值、还没结清的一笔。
struct Open {
    /// 百炼是第几分钟，OpenAI 是第几次提交。
    key: u64,
    id: String,
    /// 账本里记的估值。
    units: f64,
    /// 这一笔最多会收多少秒；估值是按最长的片估的，提交了才知道。
    bound: f64,
    sent: bool,
}

pub(super) struct Meter {
    book: Book,
    hold: Option<Hold>,
    app: String,
    time: Time,
    rate: Rate,
    quote: Quote,
    id: String,
    open: Vec<Open>,
    units: f64,
    usd: f64,
    /// 结清的都是按服务报的 token 或秒数算的。
    exact: bool,
    renewed: SystemTime,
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
            units: 0.0,
            usd: 0.0,
            exact: true,
            renewed: now,
            time,
        })
    }

    /// 模拟的连接：照样算用量，不碰账本。
    pub fn simulate(&mut self) {
        self.book = Ledger::Off.book("audio", self.rate.service);
        self.hold = None;
    }

    /// 发音频之前都要过：没超报价，预占也没过期。隔了很久才来的，先在这里续上。
    pub fn check(&mut self) -> Result<(), Refused> {
        let bound: f64 = self.open.iter().map(|o| o.bound).sum();
        if self.usd + bound * self.rate.second > self.quote.usd + 1e-6 {
            return Err(Refused);
        }
        let now = self.time.wall();
        // 时钟往回拨了也当作该续了。
        if now
            .duration_since(self.renewed)
            .map_or(true, |d| d >= RENEW)
        {
            if let Some(hold) = &mut self.hold {
                hold.renew_at(now).map_err(|_| Refused)?;
            }
            self.renewed = now;
        }
        Ok(())
    }

    /// 新的一笔：先记估值，再把预占减到 `left` 秒的钱。哪一步不成都不许发。
    pub fn begin(
        &mut self,
        key: u64,
        estimate: f64,
        bound: f64,
        left: f64,
        within: Duration,
    ) -> Result<(), Refused> {
        self.check()?;
        let id = format!("{}-{key}", self.id);
        let now = self.time.wall();
        let entry = self.entry(estimate, estimate * self.rate.second, now);
        let begun = self.book.begin_request(&id, &entry).is_ok();
        let settled = begun
            && self.hold.as_mut().is_none_or(|hold| {
                hold.settle_at((left * self.rate.second).min(self.quote.usd), now)
                    .is_ok()
            });
        if !settled {
            self.finish(&id, None, within);
            return Err(Refused);
        }
        self.renewed = now;
        self.open.push(Open {
            key,
            id,
            units: estimate,
            bound,
            sent: false,
        });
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
    pub fn settle(&mut self, key: u64, seconds: f64, within: Duration) {
        if !seconds.is_finite() || seconds < 0.0 {
            return;
        }
        if let Some(i) = self.open.iter().position(|o| o.key == key) {
            let open = self.open.remove(i);
            self.pay(&open.id, seconds, seconds * self.rate.second, within);
        }
    }

    /// 百炼报的累计用量。盖过的分钟按「累计 − 已结清的」结；最新的一笔等到 `last`，免得后来多出的没处记。
    pub fn used(&mut self, used: Used, last: bool, within: Duration) {
        let count = if last {
            self.open.len()
        } else {
            self.open
                .iter()
                .take(self.open.len().saturating_sub(1))
                .take_while(|o| ((o.key + 1) * MINUTE) as f64 <= used.seconds)
                .count()
        };
        if count == 0 || !used.seconds.is_finite() {
            return;
        }
        let usd = match (used.tokens, self.rate.tokens) {
            (Some([i, o]), Some([input, output])) => i as f64 * input + o as f64 * output,
            _ => {
                self.exact = false;
                used.seconds * self.rate.second
            }
        };
        let usd = (usd - self.usd).max(0.0);
        let units = (used.seconds - self.units).max(0.0);
        let paid: Vec<_> = self.open.drain(..count).collect();
        let whole: f64 = paid.iter().map(|o| o.units).sum();
        for open in paid {
            let share = open.units / whole;
            self.pay(&open.id, units * share, usd * share, within);
        }
    }

    /// 估值记了、音频却一点没发出去的，撤掉。
    pub fn revoke_unsent(&mut self, within: Duration) {
        while let Some(i) = self.open.iter().position(|o| !o.sent) {
            let open = self.open.remove(i);
            self.finish(&open.id, None, within);
        }
    }

    /// 到现在花了多少；没结清的按账本里的估值算。
    pub fn usage(&self) -> Usage {
        let open: f64 = self.open.iter().map(|o| o.units).sum();
        Usage {
            service: self.rate.service.into(),
            unit: self.rate.unit.into(),
            units: self.units + open,
            usd: self.usd + open * self.rate.second,
            estimated: !self.open.is_empty() || !self.exact,
        }
    }

    /// 不等锁：预占留着，15 分钟后自己过期。
    pub fn abandon(&mut self) {
        std::mem::forget(self.hold.take());
        self.open.clear();
    }

    fn pay(&mut self, id: &str, units: f64, usd: f64, within: Duration) {
        self.units += units;
        self.usd += usd;
        let entry = self.entry(units, usd, self.time.wall());
        self.finish(id, Some(&entry), within);
    }

    /// 写不进去就留着估值：宁可多记。
    fn finish(&self, id: &str, actual: Option<&Entry>, _within: Duration) {
        // F1：换成带时限的结清，最多等 `_within`。
        let _ = self.book.finish_request(id, actual);
    }

    fn entry(&self, units: f64, usd: f64, now: SystemTime) -> Entry {
        let usage = Usage {
            service: self.rate.service.into(),
            unit: self.rate.unit.into(),
            units,
            usd,
            estimated: !self.exact,
        };
        let mut entry = Entry::of(&self.app, &usage);
        entry.at = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        entry
    }
}

/// 超了报价，或预占续不上：不能再发了。
#[derive(Debug)]
pub(super) struct Refused;
