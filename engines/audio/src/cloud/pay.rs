use super::{LongFile, Pieces, Region, Reported, TOKEN_UNITS, token_rates, unit};
use crate::{
    store::Paid,
    time::{Frame, RATE},
};
use engine_core::{
    call::{Prices, Usage},
    spend::{Book, Hold},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Rate {
    pub service: String,
    pub unit: String,
    pub usd_per_unit: f64,
    /// 按 token 收费的，输入、输出各多少钱；这时 `usd_per_unit` 只是报价用的上界。
    pub tokens: Option<[f64; 2]>,
}

/// 报价时百炼一秒录音最多算几个输入、输出 token（实测输入 12.6、输出最多 6）。
const TOKENS_PER_SECOND: [f64; 2] = [13.0, 10.0];
const OPENAI_SECOND: f64 = 7.5e-05;

impl Rate {
    /// 默认单价和工具清单 `audio_transcribe_cloud.json` 一致，`prices` 里有的用它的。
    pub fn new(service: &str, region: Region, prices: &Prices) -> Self {
        let unit = unit(service, region);
        let second = prices.get(service, unit);
        let tokens = token_rates(service, region).map(|[i, o]| {
            let [input, output] = TOKEN_UNITS;
            [
                prices.get(service, input).unwrap_or(i),
                prices.get(service, output).unwrap_or(o),
            ]
        });
        let usd_per_unit = match tokens {
            // 每秒的上界跟着 token 单价走，进位到千万分之一美元；另写的秒价只能抬高它。
            Some([i, o]) if i >= 0.0 && o >= 0.0 => {
                let bound = i * TOKENS_PER_SECOND[0] + o * TOKENS_PER_SECOND[1];
                ((bound * 1e7).ceil() / 1e7).max(second.unwrap_or(0.0))
            }
            // 单价填错了：报价算不出来，由 `core` 拦下。
            Some(_) => f64::NAN,
            None => second.unwrap_or(OPENAI_SECOND),
        };
        Self {
            service: service.into(),
            unit: unit.into(),
            usd_per_unit,
            tokens,
        }
    }

    pub fn estimate(&self, frames: Frame) -> Usage {
        let mut usage = self.actual(frames.div_ceil(u64::from(RATE)) as f64);
        usage.estimated = true;
        usage
    }

    pub fn actual(&self, seconds: f64) -> Usage {
        Usage {
            service: self.service.clone(),
            unit: self.unit.clone(),
            units: seconds,
            usd: seconds * self.usd_per_unit,
            estimated: false,
        }
    }

    /// 照服务报的结清，单价用 `paid` 提交那时的：隔天来取，价可能改过。
    /// 按 token 收费却缺 token（或没存下当时的单价），就按秒的上界算，标成估的。
    pub fn settled(&self, paid: &Paid, reported: Reported) -> Usage {
        let mut usage = paid.estimate.clone();
        if let Some(seconds) = reported.seconds {
            if usage.units != 0.0 {
                usage.usd *= seconds / usage.units;
            }
            usage.units = seconds;
        }
        usage.estimated = match (reported.tokens, paid.token_usd) {
            (Some([input, output]), Some([i, o])) => {
                usage.usd = input as f64 * i + output as f64 * o;
                false
            }
            _ => self.tokens.is_some() || reported.seconds.is_none(),
        };
        usage
    }
}

pub enum Route<'a> {
    Pieces(&'a mut dyn Pieces),
    Long {
        file: &'a LongFile,
        count: Option<u8>,
    },
}

pub struct Payer<'a> {
    pub route: Route<'a>,
    pub rate: Rate,
    pub book: Book,
    pub app: String,
    pub hold: &'a mut Hold,
    pub quoted: f64,
    pub redo: Option<&'a str>,
    pub spent: Usage,
    /// 这一次交出去过要付钱的请求（受理了，或不知道受没受理）；单价为 0 时看金额看不出来。
    pub sent: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reported_tokens_decide_the_amount_and_seconds_only_bound_it() {
        let rate = Rate::new("bailian", Region::Beijing, &Prices::new());
        let paid = Paid {
            id: String::new(),
            piece: 0,
            estimate: rate.estimate(270 * u64::from(RATE)),
            start_ms: 0,
            end_ms: 270_000,
            task: None,
            answered: None,
            token_usd: rate.tokens,
            agreed: false,
            reported: None,
        };
        // 实测的一片：270 秒，3371 个输入、1652 个输出
        let exact = rate.settled(
            &paid,
            Reported {
                seconds: Some(270.0),
                tokens: Some([3371, 1652]),
            },
        );
        assert!((exact.usd - (3371.0 * 0.111e-6 + 1652.0 * 0.375e-6)).abs() < 1e-12);
        assert_eq!((exact.units, exact.estimated), (270.0, false));
        assert!(exact.usd < paid.estimate.usd);
        let plain = rate.settled(
            &paid,
            Reported {
                seconds: Some(270.0),
                tokens: None,
            },
        );
        assert_eq!(plain, paid.estimate);
    }
}
