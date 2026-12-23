//! 流式转写：推 16 kHz 单声道 PCM，取回逐句文字（`docs/design.md` §9）。只在 Rust 库，不进命令行。
//!
//! 同步，没有后台线程：[`Session::poll`] 除了交事件还负责收发、认字、查期限、续预占，要一直调。

mod bailian;
#[cfg(any(test, feature = "samples"))]
pub mod fake;
#[allow(dead_code)]
mod live;
mod openai;
#[cfg(test)]
mod probe;
mod resample;
mod socket;

use std::time::{Duration, Instant};

use engine_core::{
    call::{Prices, Quote, Usage, Zeroizing},
    spend::{Ledger, Why},
};

use crate::{Error, cloud::Region, transcript::Segment};
use live::Live;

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
    /// 有人说话、却没拿到文字的时间段（毫秒，原时间线）。
    pub gaps: Vec<[u64; 2]>,
    pub end: End,
    /// 云端会话的用量；本机是 `None`。
    pub usage: Option<Usage>,
    pub language: Option<String>,
}

/// 连上并等服务准备好，全部加起来不超过 `timeout`；之后都不阻塞。
#[allow(dead_code)] // 会话接上就用
pub(crate) fn connect(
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
