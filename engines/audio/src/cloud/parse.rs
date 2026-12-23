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
/// 返回 `None` 表示没有文字字段或这一句的时间不合法；返回 `Some(None)` 表示该句没有文字。
/// 说话人、逐词的数据不合法只丢它们，文字和句子的时间留着。
pub(crate) fn parse_bailian_sentence(sentence: &Value, delay_ms: u64) -> Option<Option<Utterance>> {
    let [start_ms, end_ms] = parse_span(sentence, delay_ms)?;
    let text = sentence["text"].as_str()?;

    let mut words = parse_words(&sentence["words"], delay_ms).unwrap_or_default();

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
        start_ms,
        end_ms,
        speaker: parse_speaker(sentence),
        text: text.to_owned(),
        words,
    }))
}

fn parse_span(value: &Value, delay_ms: u64) -> Option<[u64; 2]> {
    let begin = parse_ms(&value["begin_time"])?;
    let end = parse_ms(&value["end_time"]).filter(|end| *end >= begin)?;
    Some([begin, end].map(|ms| ms.saturating_sub(delay_ms)))
}

fn parse_speaker(sentence: &Value) -> Option<u32> {
    parse_ms(&sentence["speaker_id"]).and_then(|id| u32::try_from(id).ok())
}

/// 有一个词不合法就整句都不要逐词时间。
fn parse_words(words: &Value, delay_ms: u64) -> Option<Vec<Word>> {
    words
        .as_array()?
        .iter()
        .map(|w| {
            let [start_ms, end_ms] = parse_span(w, delay_ms)?;
            let punctuation = match &w["punctuation"] {
                Value::Null => "",
                v => v.as_str()?,
            };
            Some(Word {
                start_ms,
                end_ms: Some(end_ms),
                text: format!("{}{punctuation}", w["text"].as_str()?),
            })
        })
        .collect()
}

fn text_of(value: &Value) -> Option<&str> {
    value["text"].as_str().filter(|s| !s.trim().is_empty())
}

/// 只有文字、没有逐词时间的一句。
fn plain(text: &str, start_ms: u64, end_ms: u64) -> Utterance {
    Utterance {
        start_ms,
        end_ms,
        text: text.to_owned(),
        ..Utterance::default()
    }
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
        vec![plain(text, 0, piece_duration_ms)]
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
        match parse_bailian_sentence(sent, delay_ms) {
            Some(Some(mut u)) => {
                // 直传不区分说话人。
                u.speaker = None;
                vec![u]
            }
            Some(None) => Vec::new(),
            // 句子的时间不合法，照样留下文字；哪里都没有文字的才是坏响应。
            None => {
                let text = text_of(&val["output"]).or_else(|| text_of(sent))?;
                vec![plain(text, 0, piece_duration_ms)]
            }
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
        && let Some(text) = text_of(&val["output"])
    {
        utterances.push(plain(text, 0, piece_duration_ms));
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

/// 解析百炼长文件结果 JSON（带 `speaker_id` 与逐词时间）；另给分句是不是比全文少字。
/// 钱已经付了，有文字的句子都留下；没有能用的句子时全文算一句、占整个文件。
pub(crate) fn parse_bailian_long_result(body: &[u8], delay_ms: u64) -> Option<(Raw, bool)> {
    let val: Value = serde_json::from_slice(body).ok()?;
    let transcripts = val.get("transcripts")?.as_array()?;
    if transcripts.is_empty() {
        return None;
    }
    // 没报时长就给个最大值，合并时收到片尾。
    let total = parse_ms(&val["properties"]["original_duration_in_milliseconds"])
        .map_or(u64::MAX, |ms| ms.saturating_sub(delay_ms));
    let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).count();
    let mut raw = Raw::default();
    let mut short = false;
    for transcript in transcripts {
        let text = transcript["text"].as_str();
        let (found, broken) = match &transcript["sentences"] {
            Value::Array(items) => (
                parse_sentences(items, delay_ms, total),
                items.iter().any(|s| !s["text"].is_string()),
            ),
            other => (Vec::new(), !other.is_null() || text.is_none()),
        };
        if !found.is_empty() {
            let kept: usize = found.iter().map(|u| letters(&u.text)).sum();
            short |= broken || letters(text.unwrap_or("")) > kept;
            raw.utterances.extend(found);
        } else if let Some(text) = text_of(transcript) {
            raw.utterances.push(plain(text, 0, total));
        } else if broken {
            // 一个字都没有、又有读不懂的：坏响应，不当成静音
            return None;
        }
    }
    Some((raw, short))
}

/// 有文字的各句；时间不合法的取前后两句之间。
fn parse_sentences(sentences: &[Value], delay_ms: u64, total: u64) -> Vec<Utterance> {
    let mut parsed: Vec<(bool, Utterance)> = sentences
        .iter()
        .filter_map(
            |sentence| match parse_bailian_sentence(sentence, delay_ms) {
                Some(u) => u.map(|u| (true, u)),
                None => {
                    let mut u = plain(text_of(sentence)?, 0, 0);
                    u.speaker = parse_speaker(sentence);
                    Some((false, u))
                }
            },
        )
        .collect();
    let mut start = 0;
    for i in 0..parsed.len() {
        if !parsed[i].0 {
            let next = parsed[i + 1..].iter().find(|(timed, _)| *timed);
            let end = next.map_or(total, |(_, u)| u.start_ms).max(start);
            (parsed[i].1.start_ms, parsed[i].1.end_ms) = (start, end);
        } else {
            start = start.max(parsed[i].1.end_ms);
        }
    }
    parsed.into_iter().map(|(_, u)| u).collect()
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
        for (sentences, end) in [
            (json!([]), Some(4000)),
            (json!(null), Some(4000)),
            (json!([{"text":"hello"}]), Some(4000)),
            (json!([{"begin_time":0,"end_time":1000}]), Some(4000)),
            (json!([{"begin_time":0,"end_time":1000}]), None),
        ] {
            let body = json!({
                "properties":{"original_duration_in_milliseconds":4100},
                "transcripts":[{"text": if end.is_some() { "hello" } else { "" },"sentences":sentences}]
            });
            let raw = parse_bailian_long_result(body.to_string().as_bytes(), 100);
            let expected = end.map(|end| vec![plain("hello", 0, end)]);
            assert_eq!(raw.map(|(r, _)| r.utterances), expected, "{body}");
        }
        // 直传的文字已经在手里，留下来，时间用整片的
        for body in [
            &br#"{"output":{"text":"hello"}}"#[..],
            br#"{"output":{"text":"hello","sentence":{"text":"hello","begin_time":0}}}"#,
            br#"{"output":{"sentence":{"text":"hello","begin_time":9,"end_time":1}}}"#,
            br#"{"output":{"text":"hello","sentence":{"text":"","begin_time":0,"end_time":1000}}}"#,
        ] {
            let answer = parse_bailian_flash(body, 0, 4000).unwrap();
            assert_eq!(answer.raw.utterances.len(), 1);
            assert_eq!(answer.raw.utterances[0].text, "hello");
            assert_eq!(answer.raw.utterances[0].end_ms, 4000);
        }
    }

    #[test]
    fn bad_words_and_times_never_cost_the_text() {
        let good = json!({"text":"b","begin_time":0,"end_time":900});
        for word in [
            json!({"text":"b","begin_time":0}),
            json!({"text":"b","begin_time":5,"end_time":1}),
            json!({"text":"b","begin_time":-1,"end_time":1}),
            json!({"begin_time":0,"end_time":1}),
            json!("b"),
        ] {
            let sentence = json!({"text":"bb","begin_time":100,"end_time":900,"speaker_id":1,"words":[good, word]});
            let u = parse_bailian_sentence(&sentence, 0).unwrap().unwrap();
            assert_eq!((u.start_ms, u.end_ms, u.speaker), (100, 900, Some(1)));
            assert!(u.text == "bb" && u.words.is_empty(), "{word}");
        }
        // 缺时间的句子夹在前后两句之间，末尾的到文件结束
        let body = json!({
            "properties":{"original_duration_in_milliseconds":9000},
            "transcripts":[{"text":"","sentences":[
                {"text":"a","begin_time":0,"end_time":1000,"speaker_id":0},
                {"text":"b","begin_time":-1,"end_time":1000,"speaker_id":1},
                {"text":"c","begin_time":3000,"end_time":4000,"speaker_id":"x"},
                {"text":"d"}
            ]}]
        });
        let (raw, _) = parse_bailian_long_result(body.to_string().as_bytes(), 0).unwrap();
        let got: Vec<_> = raw
            .utterances
            .iter()
            .map(|u| (u.text.as_str(), u.start_ms, u.end_ms, u.speaker))
            .collect();
        assert_eq!(
            got,
            [
                ("a", 0, 1000, Some(0)),
                ("b", 1000, 3000, Some(1)),
                ("c", 3000, 4000, None),
                ("d", 4000, 9000, None)
            ]
        );
    }

    #[test]
    fn sentences_shorter_than_the_full_text_are_kept_and_reported() {
        for (full, middle, short) in [
            (json!("甲， 丙。"), json!({"text":""}), false),
            (json!("甲乙丙"), json!({"text":""}), true),
            (json!(null), json!({"text":null}), true),
        ] {
            let body = json!({"transcripts":[{"text":full,"sentences":[
                {"text":"甲。","begin_time":0,"end_time":500}, middle,
                {"text":"丙","begin_time":900,"end_time":1000}
            ]}]});
            let (raw, reported) =
                parse_bailian_long_result(body.to_string().as_bytes(), 0).unwrap();
            assert_eq!(
                raw.utterances,
                [plain("甲。", 0, 500), plain("丙", 900, 1000)]
            );
            assert_eq!(reported, short, "{body}");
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
