//! 逐字稿的模型（`docs/design.md` §3）。

use serde::{Deserialize, Serialize};

/// 时间准到什么程度。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Precision {
    /// 句级：段的起止和人工标注差 1 秒以内。
    Sentence,
    /// 段级：只知道在这一片里。
    Segment,
}

/// 一段：时间都是原时间线上的毫秒。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// 第几段，从 1 起，只在同一份稿里有效。
    pub n: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    /// `S1`、`S2`…；字幕文件里是原样的名字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    pub text: String,
    /// 切片接缝处，可能有几个字重复。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seam: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
}

/// 一个字或一个词。几个 `text` 顺着接起来就是段的 `text`（空格、标点跟着前一个词）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub start_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    pub text: String,
}
