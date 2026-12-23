//! 云端转写客户端（百炼与 OpenAI）、传输层与模拟服务（`docs/design.md` §6.2）。

mod bailian;
pub(crate) mod classify;
mod encode;
#[cfg(any(test, feature = "samples"))]
pub mod fake;
mod openai;
pub(crate) mod parse;
pub mod pay;
pub mod transport;

use std::{fmt, time::Duration};

use engine_core::call::Zeroizing;
use serde::{Deserialize, Serialize};

use crate::{
    backend::{Identity, Raw},
    time::RATE,
    transcript::Precision,
};

pub use bailian::{Flash, LongFile};
pub use openai::OpenAi;

/// 各云端服务的默认单价（美元/秒），与工具清单 `audio_transcribe_cloud.json` 一致。
/// 百炼按 token 收，秒价是按每秒 13 个输入、10 个输出 token 估的上界（实测输入 12.6、输出最多 6），只用来报价。
pub const RATES: &[(&str, &str, f64)] = &[
    ("bailian", "second", 5.2e-06),
    ("bailian", "second-singapore", 6.8e-06),
    ("openai", "second", 7.5e-05),
];

/// 按 token 收费的，输入、输出各多少美元一个。`Prices` 里的单位名见 [`TOKEN_UNITS`]。
pub fn token_rates(service: &str, region: Region) -> Option<[f64; 2]> {
    match (service, region) {
        ("bailian", Region::Beijing) => Some([0.111e-6, 0.375e-6]),
        ("bailian", Region::Singapore) => Some([0.152e-6, 0.476e-6]),
        _ => None,
    }
}
pub const TOKEN_UNITS: [&str; 2] = ["input-token", "output-token"];

/// 百炼长文件用的模型。
pub(crate) const LONG_MODEL: &str = "qwen-audio-3.1-asr-flash-filetrans";

/// 按服务与地域返回计费单位名。
pub fn unit(service: &str, region: Region) -> &'static str {
    match (service, region) {
        ("bailian", Region::Singapore) => "second-singapore",
        _ => "second",
    }
}

/// 百炼接入地域。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Region {
    #[default]
    Beijing,
    Singapore,
}

impl Region {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "beijing" => Some(Self::Beijing),
            "singapore" => Some(Self::Singapore),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Beijing => "beijing",
            Self::Singapore => "singapore",
        }
    }

    pub(crate) fn bailian_base(self) -> &'static str {
        match self {
            Self::Beijing => "https://dashscope.aliyuncs.com",
            Self::Singapore => "https://dashscope-intl.aliyuncs.com",
        }
    }
}

/// 一次付费请求的结局。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// 确定没被受理：可以沿用同一个编号再发。
    NotAccepted {
        error: CloudError,
        retry_after: Option<Duration>,
        /// 服务已经收到请求、明确拒绝。
        sent: bool,
        /// 值得自动重试（网络、限流）。
        again: bool,
    },
    /// 不知道受没受理：不许再发。
    Unknown(CloudError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudError {
    pub kind: Kind,
    /// 一句短中文，可带服务的错误 code，不带网址、请求原文、Key。
    pub detail: String,
    pub retry_after: Option<Duration>,
}

impl CloudError {
    pub(crate) fn new(kind: Kind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            retry_after: None,
        }
    }
}

impl fmt::Display for CloudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for CloudError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Auth,
    Quota,
    RateLimited,
    Network,
    Timeout,
    Service,
    TooLarge,
    BadAudio,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// 一片的原始结果；`usage` 留空，由上层按 `used` 结清。
    pub raw: Raw,
    pub used: Option<Used>,
}

/// 服务回报的计费用量。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Used {
    pub seconds: f64,
    /// 输入、输出 token；服务没报时是 `None`。
    pub tokens: Option<[u64; 2]>,
}

/// 分片的付费后端：一片 PCM → 一个请求。
pub trait Pieces {
    fn identity(&self) -> &Identity;
    /// `timeout` 是还能等多久，编码、组包之后才问；是 0 就不发。
    fn send(
        &mut self,
        request: &crate::backend::Request<'_>,
        timeout: &dyn Fn() -> Duration,
    ) -> Result<Answer, Failure>;
}

fn paid_timeout(timeout: &dyn Fn() -> Duration) -> Result<Duration, Failure> {
    let left = timeout();
    if left.is_zero() {
        return Err(Failure::NotAccepted {
            error: CloudError::new(Kind::Timeout, "付费请求剩余时间不足"),
            retry_after: None,
            sent: false,
            again: false,
        });
    }
    Ok(left)
}

/// 百炼长文件任务参数；说话人区分总是开。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskOptions<'a> {
    pub language: Option<&'a str>,
    pub speaker_count: Option<u8>,
}

/// 百炼异步任务轮询状态。
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    Waiting {
        running: bool,
    },
    Done {
        url: ResultUrl,
        used: Option<Used>,
    },
    /// 没有有效语音。
    Silent {
        used: Option<Used>,
    },
    Failed {
        code: String,
    },
    Missing,
}

/// 百炼任务结果临时下载链接；含签名参数，不打印、不序列化。
#[derive(Clone, PartialEq, Eq)]
pub struct ResultUrl(pub(crate) Zeroizing<String>);

impl ResultUrl {
    pub(crate) fn new(url: String) -> Self {
        Self(Zeroizing::new(url))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for ResultUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResultUrl(<redacted>)")
    }
}

/// OpenAI 分片后端的身份（无需 Key）。
pub fn openai_identity() -> Identity {
    Identity {
        route: "openai".into(),
        model: "gpt-transcribe".into(),
        region: None,
        precision: Precision::Segment,
        max_piece: Some(30 * u64::from(RATE)),
    }
}

/// 百炼 5 分钟直传后端的身份（无需 Key）。
pub fn flash_identity(region: Region) -> Identity {
    Identity {
        route: "bailian".into(),
        model: "qwen-audio-3.1-asr-flash".into(),
        region: Some(region.name().into()),
        precision: Precision::Sentence,
        max_piece: Some(280 * u64::from(RATE)),
    }
}

/// 百炼长文件后端的身份（无需 Key）。
pub fn long_identity(region: Region) -> Identity {
    Identity {
        route: "bailian".into(),
        model: LONG_MODEL.into(),
        region: Some(region.name().into()),
        precision: Precision::Sentence,
        max_piece: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn rates_match_tool_manifest() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../tools/audio_transcribe_cloud.json")).unwrap();
        let mut expected = Vec::new();
        let cost = &manifest["cost"];
        expected.push((
            cost["service"].as_str().unwrap().to_owned(),
            cost["unit"].as_str().unwrap().to_owned(),
            cost["usd_per_unit"].as_f64().unwrap(),
        ));
        for rate in manifest["rates"].as_array().unwrap() {
            expected.push((
                rate["service"].as_str().unwrap().to_owned(),
                rate["unit"].as_str().unwrap().to_owned(),
                rate["usd_per_unit"].as_f64().unwrap(),
            ));
        }
        let actual: Vec<_> = RATES
            .iter()
            .map(|(s, u, p)| ((*s).to_owned(), (*u).to_owned(), *p))
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(unit("bailian", Region::Beijing), "second");
        assert_eq!(unit("bailian", Region::Singapore), "second-singapore");
        assert_eq!(unit("openai", Region::Beijing), "second");
        assert_eq!(unit("openai", Region::Singapore), "second");
    }

    #[test]
    fn region_and_identities() {
        assert_eq!(Region::default(), Region::Beijing);
        assert_eq!(Region::from_name("beijing"), Some(Region::Beijing));
        assert_eq!(Region::from_name("singapore"), Some(Region::Singapore));
        assert_eq!(Region::from_name("us"), None);
        assert_eq!(Region::Beijing.name(), "beijing");
        assert_eq!(Region::Singapore.name(), "singapore");

        let oa = openai_identity();
        assert_eq!(oa.route, "openai");
        assert_eq!(oa.model, "gpt-transcribe");
        assert_eq!(oa.region, None);
        assert_eq!(oa.precision, Precision::Segment);
        assert_eq!(oa.max_piece, Some(30 * 16_000));

        let fl = flash_identity(Region::Singapore);
        assert_eq!(fl.route, "bailian");
        assert_eq!(fl.model, "qwen-audio-3.1-asr-flash");
        assert_eq!(fl.region.as_deref(), Some("singapore"));
        assert_eq!(fl.precision, Precision::Sentence);
        assert_eq!(fl.max_piece, Some(280 * 16_000));

        let lf = long_identity(Region::Beijing);
        assert_eq!(lf.route, "bailian");
        assert_eq!(lf.model, "qwen-audio-3.1-asr-flash-filetrans");
        assert_eq!(lf.region.as_deref(), Some("beijing"));
        assert_eq!(lf.precision, Precision::Sentence);
        assert_eq!(lf.max_piece, None);
    }

    #[test]
    fn result_url_debug_hides_contents() {
        let url = ResultUrl::new(
            "https://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/a.json?Signature=secret123"
                .into(),
        );
        let debug = format!("{url:?}");
        assert!(!debug.contains("secret123"));
        assert!(!debug.contains("aliyuncs.com"));
    }
}
