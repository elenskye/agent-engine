//! 合并：切片计划加各片原始结果 → 原时间线上的段（`docs/design.md` §4.3）。纯函数。

use crate::{backend::Raw, plan::Plan, transcript::Precision, transcript::Segment};

/// 留底里认的合并版本：升了它，没转完的旧稿接不下去，付过钱的片要重转。
pub const VERSION: u32 = 1;
/// 段是照第几套规则分的，写进续转的游标。合并结果会变就加一：旧游标数的段对不上，从头交。
pub(crate) const RULES: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// 从第 1 段起，已经定了、以后不再变的。
    pub segments: Vec<Segment>,
    /// 几个说话人；没分说话人是 0。
    pub speakers: u32,
    /// 原时间线上连续处理到哪：第一片没做完的片的起点；全做完是范围的终点。
    pub done_ms: u64,
}

mod number;
mod seam;
mod sentences;

use crate::{
    plan::Piece,
    time::{FRAMES_PER_MS, Frame},
    transcript::Word,
};
use std::collections::HashMap;

const SECOND: Frame = 1000 * FRAMES_PER_MS;

#[derive(Clone, Debug)]
struct Token {
    start: Frame,
    end: Frame,
    word_end: Option<Frame>,
    timed: bool,
    native_sentences: bool,
    text: String,
    /// 后面要补一个空格：接缝处原来的修掉了。落在段尾就不补。
    spaced: bool,
    speaker: Option<u32>,
    seam: bool,
    // 后端给出的句界；单句后端的片尾不是句界。
    boundary: bool,
}

/// `done` 是前几片的原始结果，个数等于 `plan.pieces` 就是转完了。
pub fn merge(plan: &Plan, done: &[Raw], precision: Precision) -> Merged {
    let count = done.len().min(plan.pieces.len());
    let mut segments = Vec::new();
    let mut speakers = HashMap::new();
    if precision == Precision::Segment {
        let mut previous_text = String::new();
        for (i, (piece, raw)) in plan.pieces.iter().zip(done).enumerate() {
            let text = raw
                .utterances
                .iter()
                .map(|u| u.text.as_str())
                .collect::<String>();
            let mut segment = Segment {
                n: 0,
                start_ms: plan.origin.ms(piece.frames[0]),
                end_ms: plan.origin.ms(piece.frames[1]),
                speaker: None,
                text: text.clone(),
                seam: false,
                words: vec![],
            };
            if let Some(cut) = piece.cut[0]
                && i > 0
                && plan.pieces[i - 1].cut[1] == Some(cut)
                && let Some(previous) = segments.last_mut()
            {
                seam::text(&previous_text, previous, &mut segment);
            }
            segments.push(segment);
            previous_text = text;
        }
        if count < plan.pieces.len() && count > 0 && plan.pieces[count - 1].cut[1].is_some() {
            segments.pop();
        }
        for (segment, raw) in segments.iter_mut().zip(done) {
            if !segment.text.trim().is_empty()
                && let Some(speaker) = raw.utterances.iter().find_map(|u| u.speaker)
            {
                let n = speakers.len() as u32 + 1;
                segment.speaker = Some(format!("S{}", speakers.entry(speaker).or_insert(n)));
            }
        }
        segments.retain(|s| !s.text.trim().is_empty());
    } else {
        let mut chain = Vec::new();
        for (i, (piece, raw)) in plan.pieces.iter().zip(done).enumerate() {
            let mut tokens = tokens(piece, raw);
            if let Some(cut) = piece.cut[0] {
                seam::words(&mut chain, &mut tokens, cut);
            } else {
                chain.append(&mut tokens);
            }
            let last = i + 1 == count;
            if piece.cut[1].is_none() || last {
                let safe_end = if last && count < plan.pieces.len() {
                    piece.cut[1].map(|c| c.saturating_sub(SECOND))
                } else {
                    None
                };
                sentences::emit(plan, &mut chain, safe_end, &mut segments, &mut speakers);
                chain.clear();
            }
        }
    }
    for (i, segment) in segments.iter_mut().enumerate() {
        segment.n = i as u32 + 1;
    }
    let at = plan
        .pieces
        .get(count)
        .map_or(plan.range[1], |p| p.frames[0]);
    Merged {
        segments,
        speakers: speakers.len() as u32,
        done_ms: plan.origin.ms(at),
    }
}

fn tokens(piece: &Piece, raw: &Raw) -> Vec<Token> {
    let frame = |ms: u64| {
        piece.frames[0]
            .saturating_add(ms.saturating_mul(FRAMES_PER_MS))
            .min(piece.frames[1])
    };
    let mut result = Vec::new();
    for (i, u) in raw.utterances.iter().enumerate() {
        let start = frame(u.start_ms);
        let end = frame(u.end_ms).max(start);
        if u.words.is_empty() {
            if !u.text.trim().is_empty() {
                result.push(Token {
                    start,
                    end: speech_end(piece, start, end),
                    word_end: None,
                    timed: false,
                    native_sentences: true,
                    text: u.text.clone(),
                    spaced: false,
                    speaker: u.speaker,
                    seam: false,
                    boundary: true,
                });
            }
            continue;
        }
        for (j, w) in u.words.iter().enumerate() {
            let start = frame(w.start_ms);
            let word_end = w.end_ms.map(|ms| frame(ms).max(start));
            let end = word_end
                .unwrap_or_else(|| u.words.get(j + 1).map_or(end, |next| frame(next.start_ms)));
            result.push(Token {
                start,
                end: speech_end(piece, start, end),
                word_end,
                timed: true,
                native_sentences: raw.utterances.len() > 1,
                text: w.text.clone(),
                spaced: false,
                speaker: u.speaker,
                seam: false,
                boundary: j + 1 == u.words.len()
                    && (raw.utterances.len() > 1
                        && (i + 1 < raw.utterances.len() || piece.cut[1].is_none())),
            });
        }
    }
    result
}

fn speech_end(piece: &Piece, start: Frame, end: Frame) -> Frame {
    if piece.speech.is_empty() {
        return end.max(start);
    }
    // 后端时间有抖动；字开始越过段尾时仍保留这个字。
    let i = piece.speech.partition_point(|s| s[1] < start);
    let before = i.checked_sub(1).and_then(|i| piece.speech.get(i));
    let after = piece.speech.get(i);
    let cap = match (before, after) {
        (Some(a), Some(b)) if start - a[1] < b[0].saturating_sub(start) => a[1],
        (_, Some(b)) => b[1],
        (Some(a), None) => a[1],
        (None, None) => piece.frames[1],
    };
    end.min(cap).max(start)
}
