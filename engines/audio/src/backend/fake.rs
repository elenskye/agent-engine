//! 不联网的确定性后端，测试时拨动假时钟。
use super::{Backend, Identity, Raw, Request, Utterance};
use crate::{Error, job::FakeClock, time::RATE, transcript::Precision};
use std::time::Duration;

pub struct Fake<'a> {
    identity: Identity,
    clock: &'a FakeClock,
    pub duration: Duration,
    pub durations: Vec<Duration>,
    pub fail_at: Option<usize>,
    pub calls: Vec<usize>,
}
impl<'a> Fake<'a> {
    pub fn new(clock: &'a FakeClock, duration: Duration) -> Self {
        Self {
            clock,
            duration,
            durations: vec![],
            fail_at: None,
            calls: vec![],
            identity: Identity {
                route: "local".into(),
                model: "fake-1".into(),
                region: None,
                precision: Precision::Sentence,
                max_piece: Some(u64::from(RATE) * 30),
            },
        }
    }
}
impl Backend for Fake<'_> {
    fn identity(&self) -> &Identity {
        &self.identity
    }
    fn transcribe(&mut self, request: &Request<'_>) -> Result<Raw, Error> {
        request.cancel.check()?;
        self.calls.push(request.index);
        self.clock.advance(
            self.durations
                .get(request.index)
                .copied()
                .unwrap_or(self.duration),
        );
        if self.fail_at == Some(request.index) {
            return Err(Error::Internal("模拟后端失败".into()));
        }
        let sum: i64 = request.pcm.iter().map(|&sample| i64::from(sample)).sum();
        Ok(Raw {
            utterances: vec![Utterance {
                start_ms: 0,
                end_ms: request.pcm.len() as u64 * 1000 / u64::from(RATE),
                text: format!("片 {} 内容 {}。", request.index + 1, sum),
                ..Utterance::default()
            }],
            ..Raw::default()
        })
    }
}
