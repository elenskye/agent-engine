//! 转写后端：一片 PCM 进，这一片的原始结果出（`docs/design.md` §4.1、§6）。
//!
//! 后端不知道原时间线、切片计划和留底，时间都从这一片的开头算。

use engine_core::{Cancel, call::Usage};
use serde::{Deserialize, Serialize};

use crate::{Error, time::Frame, transcript::Precision};

/// 后端是谁、能怎么喂。进设置指纹的只有 `route`、`model`、`region`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// `local`、`bailian`、`openai`。
    pub route: String,
    /// 模型和它的版本，换了就是另一份稿。
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub precision: Precision,
    /// 一片最长几帧；`None` 是整个范围一片。
    pub max_piece: Option<Frame>,
}

pub struct Request<'a> {
    /// 第几片，从 0 起。
    pub index: usize,
    pub pcm: &'a [i16],
    /// `zh`、`en`；`None` 是让后端自己认。
    pub language: Option<&'a str>,
    pub cancel: &'a Cancel,
}

/// 一片的原始结果，原样存进留底；合并只看它和切片计划。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Raw {
    pub utterances: Vec<Utterance>,
    /// 后端认出的语言。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// 后端给的一句，或整片一句；时间是从片头起的毫秒。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Utterance {
    pub start_ms: u64,
    pub end_ms: u64,
    /// 后端自己的说话人编号；合并时按出现先后重编成 `S1`…。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u32>,
    pub text: String,
    /// 没有逐字时间的后端为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<crate::transcript::Word>,
}

/// 已知本机路线的身份，无需载入库或模型。
pub fn local_identity() -> Identity {
    Identity {
        route: "local".into(),
        model: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17-int8".into(),
        region: None,
        precision: Precision::Sentence,
        max_piece: Some(30 * u64::from(crate::time::RATE)),
    }
}

/// 百炼长文件用的模型；没编云端也要认得它留下的稿。
pub(crate) const LONG_MODEL: &str = "qwen-audio-3.1-asr-flash-filetrans";

pub trait Backend {
    /// 查运行条件；已完成的稿不需要后端。
    fn prepare(&mut self) -> Result<(), Error> {
        Ok(())
    }

    fn identity(&self) -> &Identity;

    /// 转一片。同一片再转一次，结果可以不同；取消了报 [`Error::Cancelled`]。
    fn transcribe(&mut self, request: &Request<'_>) -> Result<Raw, Error>;
}

#[cfg(any(test, feature = "samples"))]
pub mod fake;
