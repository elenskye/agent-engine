//! 解析 OpenAI、百炼直传与百炼长文件的响应为 [`Raw`] 与计费秒数。

use serde_json::Value;

use crate::{
    backend::{Raw, Utterance},
    transcript::Word,
};

use super::Answer;

/// 非负有限整数毫秒（容忍如 `560.0` 的无小数浮点表示，拒绝负数、小数和非数字）。
pub(crate) fn parse_ms(value: &Value) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n);
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f >= 0.0
        && f.fract() == 0.0
        && f <= (u64::MAX / 2) as f64
    {
        return Some(f as u64);
    }
    None
}

pub(crate) fn parse_non_neg_seconds(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn is_latin_or_digit(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || (c.is_alphabetic() && matches!(c, '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}'))
}

fn is_latin_digit_or_punct(c: char) -> bool {
    is_latin_or_digit(c)
        || c.is_ascii_punctuation()
        || matches!(c, '’' | '‘' | '”' | '“' | '—' | '–' | '…')
}

/// 解析百炼的一句（直传和长文件共用结构）。
/// 返回 `None` 表示响应格式或时间戳不合法；返回 `Some(None)` 表示该句没有文字。
pub(crate) fn parse_bailian_sentence(sentence: &Value, delay_ms: u64) -> Option<Option<Utterance>> {
    let obj = sentence.as_object()?;
    let begin = parse_ms(obj.get("begin_time")?)?;
    let end = parse_ms(obj.get("end_time")?)?;
    if end < begin {
        return None;
    }
    let text = obj.get("text")?.as_str()?;

    let speaker = match obj.get("speaker_id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let id = parse_ms(v)?;
            Some(u32::try_from(id).ok()?)
        }
    };

    let mut words = Vec::new();
    match obj.get("words") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                let w = item.as_object()?;
                let wb = parse_ms(w.get("begin_time")?)?;
                let we = parse_ms(w.get("end_time")?)?;
                if we < wb {
                    return None;
                }
                let wt = w.get("text")?.as_str()?;
                let wp = match w.get("punctuation") {
                    None | Some(Value::Null) => "",
                    Some(v) => v.as_str()?,
                };
                let mut combined = String::with_capacity(wt.len() + wp.len());
                combined.push_str(wt);
                combined.push_str(wp);
                words.push(Word {
                    start_ms: wb.saturating_sub(delay_ms),
                    end_ms: Some(we.saturating_sub(delay_ms)),
                    text: combined,
                });
            }
        }
        Some(_) => return None,
    }

    if text.trim().is_empty() {
        return Some(None);
    }

    if !words.is_empty() {
        apply_english_word_spaces(&mut words, text);
        let joined: String = words.iter().map(|w| w.text.as_str()).collect();
        if joined != text {
            words.clear();
        }
    }

    Some(Some(Utterance {
        start_ms: begin.saturating_sub(delay_ms),
        end_ms: end.saturating_sub(delay_ms),
        speaker,
        text: text.to_owned(),
        words,
    }))
}

/// 英文词之间若服务未带空格，按原句实际空格把空格补在前一个词后面。
fn apply_english_word_spaces(words: &mut [Word], sentence_text: &str) {
    let mut pos = 0usize;
    for i in 0..words.len() {
        let rest = &sentence_text[pos..];
        if !rest.starts_with(words[i].text.as_str()) {
            return;
        }
        pos += words[i].text.len();
        if i + 1 >= words.len() {
            continue;
        }
        let prev_ends_ok = words[i]
            .text
            .chars()
            .next_back()
            .is_some_and(is_latin_digit_or_punct);
        let next_starts_ok = words[i + 1]
            .text
            .chars()
            .next()
            .is_some_and(is_latin_or_digit);
        if prev_ends_ok && next_starts_ok {
            let after = &sentence_text[pos..];
            if let Some(after_space) = after.strip_prefix(' ')
                && after_space.starts_with(words[i + 1].text.as_str())
            {
                words[i].text.push(' ');
                pos += 1;
            }
        }
    }
}

/// 解析 OpenAI `gpt-transcribe` 响应。一片一句、无 words，时间 0 到片长。
pub(crate) fn parse_openai(body: &[u8], piece_duration_ms: u64) -> Option<Answer> {
    let val: Value = serde_json::from_slice(body).ok()?;
    let text = val.get("text")?.as_str()?;
    let language = val
        .get("languages")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("code"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let seconds = parse_non_neg_seconds(&val["usage"]["seconds"]);
    let utterances = if text.trim().is_empty() {
        Vec::new()
    } else {
        vec![Utterance {
            start_ms: 0,
            end_ms: piece_duration_ms,
            speaker: None,
            text: text.to_owned(),
            words: Vec::new(),
        }]
    };
    Some(Answer {
        raw: Raw {
            utterances,
            language,
            usage: None,
        },
        seconds,
    })
}

/// 解析百炼 5 分钟直传响应（最多一句，无文字时交回空 `utterances`）。
pub(crate) fn parse_bailian_flash(
    body: &[u8],
    delay_ms: u64,
    piece_duration_ms: u64,
) -> Option<Answer> {
    let val: Value = serde_json::from_slice(body).ok()?;
    let output = val.get("output")?.as_object()?;
    let seconds = parse_non_neg_seconds(&val["usage"]["duration"])
        .or_else(|| parse_non_neg_seconds(&val["output"]["usage"]["duration"]));

    let sentence_val = output.get("sentence").filter(|v| !v.is_null());
    let utterances = if let Some(sent) = sentence_val {
        match parse_bailian_sentence(sent, delay_ms)? {
            Some(mut u) => {
                // 直传不区分说话人。
                u.speaker = None;
                vec![u]
            }
            None => Vec::new(),
        }
    } else {
        // 没有 sentence 字段时，必须至少有 text 字段（空字符串代表无语音）；全缺则按坏响应处理。
        let text_val = output.get("text")?;
        match text_val {
            Value::Null => Vec::new(),
            Value::String(s) if s.trim().is_empty() => Vec::new(),
            Value::String(s) => vec![Utterance {
                start_ms: 0,
                end_ms: piece_duration_ms.saturating_sub(delay_ms),
                speaker: None,
                text: s.clone(),
                words: Vec::new(),
            }],
            _ => return None,
        }
    };

    Some(Answer {
        raw: Raw {
            utterances,
            language: None,
            usage: None,
        },
        seconds,
    })
}

/// 解析百炼长文件结果 JSON（带 `speaker_id` 与逐词时间）。
pub(crate) fn parse_bailian_long_result(body: &[u8], delay_ms: u64) -> Option<Raw> {
    let val: Value = serde_json::from_slice(body).ok()?;
    let transcripts = val.get("transcripts")?.as_array()?;
    if transcripts.is_empty() {
        return None;
    }
    let mut utterances = Vec::new();
    for transcript in transcripts {
        // 少了句子却有全文、或什么都没有：坏响应，不当成静音
        let sentences = match transcript.get("sentences") {
            None | Some(Value::Null) if transcript.get("text")?.as_str()?.trim().is_empty() => {
                continue;
            }
            sentences => sentences?.as_array()?,
        };
        for sentence in sentences {
            if let Some(u) = parse_bailian_sentence(sentence, delay_ms)? {
                utterances.push(u);
            }
        }
    }
    Some(Raw {
        utterances,
        language: None,
        usage: None,
    })
}
