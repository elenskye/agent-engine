//! App 交的后备（v0.5 Phase 5，`docs/decisions/0009`）：`web_fetch` 的 `via: auto` 本机（含渲染）、Tavily 都没取到时，
//! 最后交给 App 自己的办法取（Pith 交 Claude 的 `web_fetch`）。放进 `tools::Web::fallback`。
//!
//! - 交过去的网址已经照名单、出现过的网址、robots.txt 查过；交回的照同一条路取正文（不是验证页、有正文才算）。
//! - 后备花不花钱、要不要问站主、记不记账由 App 定（那是 App 自己的模型调用）；引擎的报价只算 Tavily。

use crate::Error;
use engine_core::Cancel;

/// 后备取回的网页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallen {
    /// 最后的网址（不知道就照交过去的写）。
    pub url: String,
    /// 内容的类型：`text/html`、`text/markdown`、`text/plain`（不知道就 `None`，按内容判断）。
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// App 交的后备。同步的；`cancel` 由 App 照常查。
pub trait Fallback: Send + Sync {
    /// 给人、给模型看的名字（如「Claude web_fetch」）：结果里写「来自：App 的后备（Claude web_fetch）」。
    fn name(&self) -> &str;
    /// 取一个网址。没取到交 [`Error::FallbackFailed`]（`why` 一句中文原因）或 [`Error::Cancelled`]。
    fn fetch(&self, url: &str, cancel: &Cancel) -> Result<Fallen, Error>;
}
