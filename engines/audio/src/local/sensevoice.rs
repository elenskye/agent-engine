use std::path::Path;

use crate::{
    Error,
    backend::{Backend, Identity, Raw, Request},
};
#[cfg(any(target_os = "macos", test))]
use crate::{backend::Utterance, time::RATE, transcript::Word};

#[cfg(target_os = "macos")]
use {
    super::{LIBRARY, MODEL, TOKENS},
    crate::{backend::local_identity, sys::sherpa::Recognizer},
    std::{ffi::CStr, path::PathBuf},
};

#[cfg(any(target_os = "macos", test))]
const MAX_FRAMES: usize = 30 * RATE as usize;
/// 模型只给字的起点。片里最后一个字按这么长算（合并时还会收到语音检测的段尾）；
/// 拿两场会议的人工标注比过，照模型的 60 毫秒一格算会让段尾早 0.3 秒。
#[cfg(any(target_os = "macos", test))]
const LAST_WORD_MS: u64 = 360;

/// SenseVoice-Small int8，本机离线识别；第一次转写时才载入模型。
pub struct SenseVoice {
    identity: Identity,
    #[cfg(target_os = "macos")]
    dir: PathBuf,
    #[cfg(target_os = "macos")]
    recognizer: Option<Recognizer>,
    #[cfg(target_os = "macos")]
    language: &'static CStr,
}

impl SenseVoice {
    pub fn new(dir: impl AsRef<Path>) -> Result<Self, Error> {
        let dir = dir.as_ref();
        super::check(dir)?;
        #[cfg(target_os = "macos")]
        {
            Ok(Self {
                identity: local_identity(),
                dir: dir
                    .canonicalize()
                    .map_err(|_| Error::NoLocalModel("找不到本机转写安装目录".into()))?,
                recognizer: None,
                language: c"auto",
            })
        }
        #[cfg(not(target_os = "macos"))]
        Err(super::UNSUPPORTED)
    }
}

impl Backend for SenseVoice {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn transcribe(&mut self, request: &Request<'_>) -> Result<Raw, Error> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = request;
            Err(super::UNSUPPORTED)
        }
        #[cfg(target_os = "macos")]
        {
            request.cancel.check()?;
            if request.pcm.len() > MAX_FRAMES {
                return Err(Error::Internal("SenseVoice 切片超过 30 秒".into()));
            }
            // 太短无法形成有效的特征窗口。
            if request.pcm.len() < RATE as usize / 10 {
                return Ok(Raw::default());
            }
            let language = match request.language {
                Some("zh") => c"zh",
                Some("en") => c"en",
                _ => c"auto",
            };
            if self.recognizer.is_none() || self.language != language {
                self.recognizer = None;
                super::check_files(&self.dir)?;
                self.recognizer = Some(Recognizer::new(
                    &self.dir.join(LIBRARY),
                    &self.dir.join(MODEL),
                    &self.dir.join(TOKENS),
                    language,
                )?);
                self.language = language;
            }
            request.cancel.check()?;
            let result = self.recognizer.as_mut().unwrap().recognize(request.pcm)?;
            request.cancel.check()?;
            Ok(to_raw(
                &result.text,
                &result.language,
                &result.tokens,
                request.pcm.len() as u64 * 1000 / u64::from(RATE),
            ))
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn language_code(label: &str) -> Option<String> {
    let label = label
        .strip_prefix("<|")
        .and_then(|s| s.strip_suffix("|>"))
        .unwrap_or(label);
    match label {
        "zh" | "en" | "ja" | "ko" | "yue" => Some(label.into()),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", test))]
fn clean_marks(text: &str, language: &mut Option<String>) -> String {
    let mut rest = text;
    let mut clean = String::new();
    while let Some((before, after)) = rest.split_once("<|") {
        let Some((mark, tail)) = after.split_once("|>") else {
            break;
        };
        clean.push_str(before);
        if language.is_none() {
            *language = language_code(mark);
        }
        rest = tail;
    }
    clean.push_str(rest);
    clean.replace('▁', " ")
}

#[cfg(any(target_os = "macos", test))]
fn is_han(c: char) -> bool {
    matches!(c, '\u{3005}' | '\u{3007}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2ffff}' | '\u{30000}'..='\u{323af}')
}

/// 模型有时把句读连吐两个（`了。。`、`Okay,,`、`week,.`），留后一个；省略号不动。
#[cfg(any(target_os = "macos", test))]
fn single_stop(text: &str) -> String {
    let stop = |c: char| matches!(c, ',' | '.' | '，' | '。');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(stop) {
        let run = &rest[start..];
        let run = &run[..run.find(|c| !stop(c)).unwrap_or(run.len())];
        out.push_str(&rest[..start]);
        if run.len() > 2 && run.bytes().all(|b| b == b'.') {
            out.push_str(run);
        } else {
            out.extend(run.chars().next_back());
        }
        rest = &rest[start + run.len()..];
    }
    out.push_str(rest);
    out
}

/// v2.0.4 的 SenseVoice 在模型内做 ITN，英文样本中的 27 对应 2、7 两个 token。
/// 全文与 token 去掉特殊标记、空白后应一致。若将来出现改写不一致的结果，
/// 保留模型全文为一个带首字时间的词，不给改写过的各字编造时间。
/// 空白及标点附在前一词，汉字单独成词，英语子词以空白为界；句尾只取最后有字的 token。
#[cfg(any(target_os = "macos", test))]
fn to_raw(text: &str, lang: &str, tokens: &[(String, f32)], piece_ms: u64) -> Raw {
    let mut language = language_code(lang);
    let text = clean_marks(text, &mut language);
    let mut words: Vec<Word> = Vec::new();
    let mut boundary = true;
    let mut previous_han = false;
    let mut leading = String::new();
    let mut last_ms = 0;
    for (token, seconds) in tokens {
        let token = clean_marks(token, &mut language);
        let start_ms = ((*seconds * 1000.0).round() as u64).min(piece_ms);
        for c in token.chars() {
            if c.is_whitespace() {
                if let Some(word) = words.last_mut()
                    && !word.text.ends_with(' ')
                {
                    word.text.push(' ');
                }
                boundary = true;
            } else if c.is_alphanumeric() {
                let han = is_han(c);
                if words.is_empty() || boundary || han || previous_han {
                    words.push(Word {
                        start_ms,
                        end_ms: None,
                        text: std::mem::take(&mut leading),
                    });
                }
                words.last_mut().unwrap().text.push(c);
                boundary = false;
                previous_han = han;
                last_ms = start_ms;
            } else if let Some(word) = words.last_mut() {
                word.text.push(c);
            } else {
                leading.push(c);
            }
        }
    }
    let mut raw = Raw {
        language,
        ..Raw::default()
    };
    let Some(last) = words.last_mut() else {
        return raw;
    };
    last.text.truncate(last.text.trim_end().len());
    let matched = words
        .iter()
        .flat_map(|w| w.text.chars())
        .filter(|c| !c.is_whitespace())
        .eq(text.chars().filter(|c| !c.is_whitespace()));
    for word in &mut words {
        word.text = single_stop(&word.text);
    }
    let joined: String = words.iter().map(|w| w.text.as_str()).collect();
    if !text.chars().any(char::is_alphanumeric) {
        return raw;
    }
    let start_ms = words[0].start_ms;
    let joined = if matched {
        joined
    } else {
        let text = single_stop(text.trim());
        words = vec![Word {
            start_ms,
            end_ms: None,
            text: text.clone(),
        }];
        text
    };
    raw.utterances.push(Utterance {
        start_ms,
        end_ms: (last_ms + LAST_WORD_MS).min(piece_ms),
        text: joined,
        words,
        speaker: None,
    });
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(text: &str, lang: &str, tokens: &[(&str, f32)]) -> Raw {
        let tokens = tokens
            .iter()
            .map(|(s, t)| (s.to_string(), *t))
            .collect::<Vec<_>>();
        to_raw(text, lang, &tokens, 4000)
    }

    #[test]
    fn doubled_stops() {
        for (text, want) in [
            ("了。。", "了。"),
            ("Okay,, does", "Okay, does"),
            ("Ho,.", "Ho."),
            ("so... 3.14", "so... 3.14"),
            ("what?.", "what?."),
        ] {
            assert_eq!(single_stop(text), want);
        }
        let raw = result(
            "好了。。",
            "zh",
            &[("好", 0.2), ("了", 0.4), ("。", 0.6), ("。", 0.7)],
        );
        assert_eq!(raw.utterances[0].text, "好了。");
        assert_eq!(raw.utterances[0].words[1].text, "了。");
    }

    #[test]
    fn words_and_timing() {
        let raw = result(
            "你好，Good morning, Let's go 27次。",
            "<|zh|>",
            &[
                ("<|HAPPY|>", 0.0),
                ("你", 0.2),
                ("好", 0.4),
                ("，", 0.9),
                ("Good", 1.0),
                ("▁mor", 1.2),
                ("ning", 1.3),
                (",", 1.4),
                (" Let", 1.6),
                ("'", 1.7),
                ("s", 1.8),
                (" go", 2.0),
                (" ", 2.2),
                ("2", 2.3),
                ("7", 2.4),
                ("次", 2.5),
                ("。", 3.8),
                ("<|Speech|>", 3.9),
            ],
        );
        assert_eq!(raw.language.as_deref(), Some("zh"));
        let u = &raw.utterances[0];
        assert_eq!(u.text, "你好，Good morning, Let's go 27次。");
        assert_eq!((u.start_ms, u.end_ms), (200, 2860));
        assert_eq!(
            u.words
                .iter()
                .map(|w| (w.text.as_str(), w.start_ms))
                .collect::<Vec<_>>(),
            [
                ("你", 200),
                ("好，", 400),
                ("Good ", 1000),
                ("morning, ", 1200),
                ("Let's ", 1600),
                ("go ", 2000),
                ("27", 2300),
                ("次。", 2500)
            ]
        );
        assert!(u.words.iter().all(|w| w.end_ms.is_none()));
    }

    #[test]
    fn rewritten_text_keeps_first_token_time() {
        let raw = result(
            "27元。",
            "",
            &[
                ("<|yue|>", 0.0),
                ("二", 0.3),
                ("十", 0.5),
                ("七", 0.7),
                ("元", 0.9),
                ("。", 3.0),
            ],
        );
        assert_eq!(raw.language.as_deref(), Some("yue"));
        let u = &raw.utterances[0];
        assert_eq!(u.text, "27元。");
        assert_eq!(
            u.words,
            [Word {
                start_ms: 300,
                end_ms: None,
                text: "27元。".into()
            }]
        );
        assert_eq!(u.end_ms, 1260);
    }

    #[test]
    fn marks_and_silence() {
        for lang in ["zh", "en", "ja", "ko", "yue"] {
            let mark = format!("<|{lang}|>");
            let raw = result(
                &format!("{mark}<|HAPPY|>。"),
                "",
                &[(&mark, 0.0), ("<|Speech|>", 0.1), ("。", 0.2)],
            );
            assert_eq!(raw.language.as_deref(), Some(lang));
            assert!(raw.utterances.is_empty());
        }
        assert!(result("", "", &[]).utterances.is_empty());
    }

    #[test]
    fn last_word_does_not_exceed_piece() {
        let raw = result("字。", "", &[("字", 3.98), ("。", 4.0)]);
        assert_eq!(raw.utterances[0].end_ms, 4000);
        assert_eq!(MAX_FRAMES, 480_000);
    }
}
