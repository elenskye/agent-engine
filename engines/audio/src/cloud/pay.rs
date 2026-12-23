use super::{LongFile, Pieces, Used};
use crate::time::{Frame, RATE};
use engine_core::{
    call::Usage,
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

impl Rate {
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

    /// 服务报了 token 就按 token 算钱，没报按秒。
    pub fn used(&self, used: Used) -> Usage {
        let mut usage = self.actual(used.seconds);
        if let (Some([input, output]), Some([i, o])) = (used.tokens, self.tokens) {
            usage.usd = input as f64 * i + output as f64 * o;
        }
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
        let rate = Rate {
            service: "bailian".into(),
            unit: "second".into(),
            usd_per_unit: 5.2e-6,
            tokens: crate::cloud::token_rates("bailian", crate::cloud::Region::Beijing),
        };
        // 实测的一片：270 秒，3371 个输入、1652 个输出
        let exact = rate.used(Used {
            seconds: 270.0,
            tokens: Some([3371, 1652]),
        });
        assert!((exact.usd - (3371.0 * 0.111e-6 + 1652.0 * 0.375e-6)).abs() < 1e-12);
        assert_eq!((exact.units, exact.estimated), (270.0, false));
        assert!(exact.usd < rate.estimate(270 * u64::from(RATE)).usd);
        let plain = rate.used(Used {
            seconds: 270.0,
            tokens: None,
        });
        assert_eq!(plain, rate.actual(270.0));
    }
}
