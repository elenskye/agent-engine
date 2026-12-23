use super::{LongFile, Pieces};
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
