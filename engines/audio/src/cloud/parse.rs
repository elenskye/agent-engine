//! 解析 OpenAI、百炼直传与百炼长文件的响应为 [`Raw`] 与计费秒数。

use serde_json::Value;

use crate::{
    backend::{Raw, Utterance},
    transcript::Word,
};

use super::{Answer, Reported};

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

/// 百炼的用量：秒数和 token 各取各的，外层没有就看里层。
pub(crate) fn parse_used(outer: &Value, inner: &Value) -> Reported {
    let tokens = |usage: &Value| match [&usage["input_tokens"], &usage["output_tokens"]]
        .map(Value::as_u64)
    {
        [Some(input @ 1..), Some(output)] => Some([input, output]),
        _ => None,
    };
    let seconds = |usage: &Value| parse_non_neg_seconds(&usage["duration"]);
    Reported {
        seconds: seconds(outer).or_else(|| seconds(inner)),
        tokens: tokens(outer).or_else(|| tokens(inner)),
    }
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
        apply_word_spaces(&mut words, text);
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

/// 按原句补上服务省略的空白。
fn apply_word_spaces(words: &mut [Word], sentence_text: &str) {
    let mut rest = sentence_text;
    for i in 0..words.len() {
        let mut start = 0;
        while !rest[start..].starts_with(words[i].text.as_str()) {
            let Some(c) = rest[start..].chars().next().filter(|c| c.is_whitespace()) else {
                return;
            };
            start += c.len_utf8();
        }
        let len = words[i].text.len();
        if i == 0 {
            words[i].text.insert_str(0, &rest[..start]);
        } else {
            words[i - 1].text.push_str(&rest[..start]);
        }
        rest = &rest[start + len..];
    }
    if rest.trim().is_empty() {
        words.last_mut().unwrap().text.push_str(rest);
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
    let used = Reported {
        seconds: parse_non_neg_seconds(&val["usage"]["seconds"]),
        tokens: None,
    };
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
        used,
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
    let used = parse_used(&val["usage"], &val["output"]["usage"]);

    let sentence_val = output.get("sentence").filter(|v| !v.is_null());
    let mut utterances = if let Some(sent) = sentence_val {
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
            Value::String(_) => Vec::new(),
            _ => return None,
        }
    };

    // 有全文、没有句子：钱已经付了，按整片的时间留下全文。
    if utterances.is_empty()
        && let Some(text) = output.get("text").and_then(Value::as_str)
        && !text.trim().is_empty()
    {
        utterances.push(Utterance {
            start_ms: 0,
            end_ms: piece_duration_ms,
            speaker: None,
            text: text.to_owned(),
            words: Vec::new(),
        });
    }
    Some(Answer {
        raw: Raw {
            utterances,
            language: None,
            usage: None,
        },
        used,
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
        let before = utterances.len();
        for sentence in sentences {
            if let Some(u) = parse_bailian_sentence(sentence, delay_ms)? {
                utterances.push(u);
            }
        }
        if utterances.len() == before
            && transcript
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        {
            return None;
        }
    }
    Some(Raw {
        utterances,
        language: None,
        usage: None,
    })
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_takes_tokens_only_when_the_service_counts_them() {
        let used = |outer, inner| {
            let used = parse_used(&outer, &inner);
            (used.seconds, used.tokens)
        };
        let full = json!({"duration":270,"input_tokens":3371,"output_tokens":1652});
        let both = (Some(270.0), Some([3371, 1652]));
        assert_eq!(used(full.clone(), json!(null)), both);
        assert_eq!(used(json!(null), full.clone()), both);
        assert_eq!(used(json!({"duration":3}), full), (Some(3.0), both.1));
        let zero = json!({"duration":3,"input_tokens":0,"output_tokens":0});
        assert_eq!(used(zero, json!({})), (Some(3.0), None));
        let tokens = json!({"input_tokens":5,"output_tokens":1});
        assert_eq!(used(tokens, json!({})), (None, Some([5, 1])));
        assert_eq!(used(json!({"duration":-1}), json!({})), (None, None));
    }

    #[test]
    fn text_without_sentences_is_never_taken_as_silence() {
        assert!(
            parse_bailian_long_result(br#"{"transcripts":[{"text":"hello","sentences":[]}]}"#, 0)
                .is_none()
        );
        // 直传的文字已经在手里，留下来，时间用整片的
        for body in [
            &br#"{"output":{"text":"hello"}}"#[..],
            br#"{"output":{"text":"hello","sentence":{"text":"","begin_time":0,"end_time":1000}}}"#,
        ] {
            let answer = parse_bailian_flash(body, 0, 4000).unwrap();
            assert_eq!(answer.raw.utterances.len(), 1);
            assert_eq!(answer.raw.utterances[0].text, "hello");
            assert_eq!(answer.raw.utterances[0].end_ms, 4000);
        }
    }

    #[test]
    fn mixed_script_whitespace_keeps_word_times() {
        let sentence = json!({"text":"测试 API。 完成。","begin_time":0,"end_time":2000,"words":[
            {"text":"测试","begin_time":0,"end_time":500},
            {"text":"API","punctuation":"。","begin_time":500,"end_time":1000},
            {"text":"完成","punctuation":"。","begin_time":1000,"end_time":2000}
        ]});
        let utterance = parse_bailian_sentence(&sentence, 0).unwrap().unwrap();
        assert_eq!(utterance.words.len(), 3);
    }
}
