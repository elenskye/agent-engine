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

/// 完成稿的 WebVTT 字幕，一段一条。文字中的换行用实体保留，避免把一条断成两条。
pub fn vtt(segments: &[Segment]) -> String {
    use std::fmt::Write;

    let timestamp = |ms: u64| {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    // 段首段尾的空格是接下一个词用的，字幕里不要。`{` 会被一些播放器（和本仓库）当成样式标记。
    let escape = |s: &str| {
        s.trim()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('{', "&#123;")
            .replace('\r', "")
            .replace('\n', "&#10;")
    };
    let mut out = String::from("WEBVTT\n\n");
    for s in segments {
        writeln!(out, "{} --> {}", timestamp(s.start_ms), timestamp(s.end_ms)).unwrap();
        if let Some(speaker) = &s.speaker {
            writeln!(out, "<v {}>{}</v>\n", escape(speaker), escape(&s.text)).unwrap();
        } else {
            writeln!(out, "{}\n", escape(&s.text)).unwrap();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtt_round_trip() {
        let segment = Segment {
            n: 1,
            start_ms: 3_723_040,
            end_ms: 3_724_500,
            speaker: Some("S1".into()),
            text: " 前一行 & < -->\n\n后一行 ".into(),
            seam: false,
            words: vec![],
        };
        let vtt = vtt(std::slice::from_ref(&segment));
        let parsed = engine_txt::subtitles(vtt.as_bytes(), &Default::default()).unwrap();
        assert_eq!(parsed.cues.len(), 1);
        let cue = &parsed.cues[0];
        assert_eq!(
            (cue.start_ms, cue.end_ms),
            (segment.start_ms, segment.end_ms)
        );
        assert_eq!(cue.voices[0].speaker, segment.speaker);
        assert_eq!(cue.voices[0].text, segment.text.trim());
        assert!(!vtt.contains("&#32;"));
    }
}
