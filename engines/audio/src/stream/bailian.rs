//! 百炼实时：`run-task` → 一直发 PCM → `finish-task` → `task-finished`。断句归服务。

use std::{
    collections::{HashSet, VecDeque},
    hash::{BuildHasher, Hasher, RandomState},
    time::{Instant, SystemTime},
};

use engine_core::call::Zeroizing;
use serde_json::{Value, json};
use tungstenite::Message as Frame;

use super::{
    live::{Fault, Live, Message, Used},
    socket::{Net, Socket, garbled, refused, wait},
};
use crate::{
    Error,
    backend::Utterance,
    cloud::{
        CloudError, Kind, Region,
        classify::Provider,
        parse::{parse_bailian_sentence, parse_ms, parse_non_neg_seconds},
    },
};

const MODEL: &str = "qwen-audio-3.1-asr-flash-streaming";
/// 停多久算一句说完（毫秒，200–6000）；这是服务的默认。
const SENTENCE_SILENCE_MS: u32 = 800;
/// 积到约 2 秒音频就不再收。
const LIMIT: u64 = 2 * 2 * 16_000;

pub(super) fn connect(
    region: Region,
    key: &Zeroizing<String>,
    language: Option<&str>,
    deadline: Instant,
) -> Result<Bailian<Net>, Error> {
    let url = match region {
        Region::Beijing => "wss://dashscope.aliyuncs.com/api-ws/v1/inference",
        Region::Singapore => "wss://dashscope-intl.aliyuncs.com/api-ws/v1/inference",
    };
    connect_to(url, key, language, deadline)
}

fn connect_to(
    url: &str,
    key: &Zeroizing<String>,
    language: Option<&str>,
    deadline: Instant,
) -> Result<Bailian<Net>, Error> {
    let net = Net::connect(Provider::Bailian, url, key, LIMIT, deadline)?;
    Bailian::open(net, language, deadline)
}

pub(super) struct Bailian<S> {
    socket: S,
    task: String,
    ready: VecDeque<Message>,
    /// 开始了一句、还没定稿，而且出过临时文字。
    drafting: bool,
    /// 上一句定稿到哪。
    end_ms: u64,
    /// 定稿过的几句：重复来的不要。
    finals: HashSet<u64>,
    used: Option<Used>,
    done: bool,
}

impl<S: Socket> Bailian<S> {
    fn open(mut socket: S, language: Option<&str>, deadline: Instant) -> Result<Self, Error> {
        let task = task_id();
        let mut parameters = json!({
            "format": "pcm",
            "sample_rate": 16_000,
            "heartbeat": true,
            "max_sentence_silence": SENTENCE_SILENCE_MS,
        });
        if let Some(language) = language {
            parameters["language_hints"] = json!([language]);
        }
        let run = json!({
            "header": {"action": "run-task", "task_id": task, "streaming": "duplex"},
            "payload": {
                "task_group": "audio", "task": "asr", "function": "recognition",
                "model": MODEL, "parameters": parameters, "input": {},
            },
        });
        socket.send(Frame::text(run.to_string()));
        wait(deadline, || match socket.poll()? {
            None => Ok(false),
            Some(text) => {
                let event = parse(&text)?;
                Ok(event["header"]["event"] == "task-started")
            }
        })?;
        Ok(Self {
            socket,
            task,
            ready: VecDeque::new(),
            drafting: false,
            end_ms: 0,
            finals: HashSet::new(),
            used: None,
            done: false,
        })
    }

    fn sentence(&mut self, sentence: &Value) {
        if !sentence.is_object() || sentence["heartbeat"] == true {
            return;
        }
        let end = sentence["sentence_end"] == true;
        let id = sentence["sentence_id"].as_u64();
        if id.is_some_and(|id| self.finals.contains(&id)) {
            return;
        }
        let text = sentence["text"].as_str().unwrap_or_default();
        let blank = text.trim().is_empty();
        if !end {
            if !blank {
                self.drafting = true;
                self.ready.push_back(Message::Draft {
                    start_ms: parse_ms(&sentence["begin_time"]),
                    commit: None,
                    text: text.to_owned(),
                });
            }
            return;
        }
        let drafted = std::mem::take(&mut self.drafting);
        if blank {
            // 出过临时文字、定稿却是空的：收起来
            if drafted {
                self.ready.push_back(Message::Draft {
                    start_ms: None,
                    commit: None,
                    text: String::new(),
                });
            }
            return;
        }
        self.finals.extend(id);
        // 时间或逐词格式不对也留下文字：钱已经付了
        let utterance = parse_bailian_sentence(sentence, 0)
            .flatten()
            .unwrap_or_else(|| {
                let start_ms = parse_ms(&sentence["begin_time"]).unwrap_or(self.end_ms);
                Utterance {
                    start_ms,
                    end_ms: parse_ms(&sentence["end_time"]).map_or(start_ms, |e| e.max(start_ms)),
                    text: text.to_owned(),
                    ..Utterance::default()
                }
            });
        self.end_ms = utterance.end_ms;
        self.ready.push_back(Message::Sentence(utterance));
    }

    /// 累计值，没变的不再交；开头几条没有 `duration`。
    fn used(&mut self, usage: &Value) {
        let used = Used {
            seconds: parse_non_neg_seconds(&usage["duration"]),
            tokens: [&usage["input_tokens"], &usage["output_tokens"]].map(Value::as_u64),
        };
        if self.used.replace(used) != Some(used) {
            self.ready.push_back(Message::Used(used));
        }
    }
}

impl<S: Socket> Live for Bailian<S> {
    fn send(&mut self, pcm: &[i16]) -> Result<bool, Fault> {
        if !self.socket.ready() {
            return Ok(false);
        }
        if !pcm.is_empty() {
            let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.socket.send(Frame::binary(bytes));
        }
        Ok(true)
    }

    fn commit(&mut self) -> Result<bool, Fault> {
        Ok(true)
    }

    fn finish(&mut self) -> Result<bool, Fault> {
        if !self.socket.ready() {
            return Ok(false);
        }
        let finish = json!({
            "header": {"action": "finish-task", "task_id": self.task, "streaming": "duplex"},
            "payload": {"input": {}},
        });
        self.socket.send(Frame::text(finish.to_string()));
        Ok(true)
    }

    fn poll(&mut self) -> Result<Option<Message>, Fault> {
        while self.ready.is_empty() && !self.done {
            let Some(text) = self.socket.poll()? else {
                break;
            };
            let event = parse(&text)?;
            // `payload.output` 里还有一份重复的用量，不看
            let payload = &event["payload"];
            self.sentence(&payload["output"]["sentence"]);
            let done = event["header"]["event"] == "task-finished";
            // 最后一条没带用量也要说：前面的数不算最后的
            if done || payload["usage"].is_object() {
                self.used(&payload["usage"]);
            }
            if done {
                self.done = true;
                self.ready.push_back(Message::Done);
            }
        }
        Ok(self.ready.pop_front())
    }

    fn close(&mut self) {
        self.socket.close();
    }
}

fn parse(text: &str) -> Result<Value, Fault> {
    let event: Value = serde_json::from_str(text).map_err(|_| garbled())?;
    let header = &event["header"];
    if header["event"] == "task-failed" {
        let code = header["error_code"].as_str().unwrap_or_default();
        let said = header["error_message"].as_str().unwrap_or_default();
        return Err(Fault::Failed(
            if code == "CLIENT_ERROR" && said.contains("timeout") {
                Error::Cloud(CloudError::new(Kind::Timeout, "云端太久没收到音频"))
            } else {
                refused(Provider::Bailian, code)
            },
        ));
    }
    Ok(event)
}

/// 每个任务不同的 UUID 样子的编号。
fn task_id() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // 每个 `RandomState` 的种子都不同
    let [a, b] = [(); 2].map(|()| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(now);
        hasher.finish()
    });
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        a >> 16 & 0xffff,
        a & 0xffff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::stream::fake::{Memory, Peer, Server, next};

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn event(name: &str, payload: Value) -> Value {
        json!({"header": {"event": name, "task_id": "t"}, "payload": payload})
    }

    fn sentence(sentence: Value, usage: Value) -> Value {
        // 真的消息里 `output` 下面还有一份重复的
        let output =
            json!({"sentence": sentence, "usage": usage, "output": {"sentence": sentence}});
        event(
            "result-generated",
            json!({"output": output, "usage": usage}),
        )
    }

    fn opened(then: impl IntoIterator<Item = Value>) -> Bailian<Memory> {
        let incoming = [event("task-started", json!({}))].into_iter().chain(then);
        Bailian::open(Memory::new(incoming), Some("zh"), soon()).unwrap()
    }

    fn drain(live: &mut impl Live) -> (Vec<Message>, Option<Fault>) {
        let mut out = Vec::new();
        loop {
            match live.poll() {
                Ok(Some(message)) => out.push(message),
                Ok(None) => return (out, None),
                Err(fault) => return (out, Some(fault)),
            }
        }
    }

    fn json_of(frame: &Frame) -> Value {
        serde_json::from_str(frame.to_text().unwrap()).unwrap()
    }

    #[test]
    fn drafts_sentences_and_cumulative_usage() {
        let zero = json!({"input_tokens": 0, "output_tokens": 0});
        let some = json!({"duration": 3, "input_tokens": 40, "output_tokens": 8});
        let words = json!([
            {"text": "测试", "punctuation": "", "begin_time": 100, "end_time": 500, "fixed": true},
            {"text": "API", "punctuation": "。", "begin_time": 500, "end_time": 900, "fixed": true},
        ]);
        let mut live = opened([
            sentence(
                json!({"begin_time": 0, "end_time": null, "sentence_end": false, "text": "", "words": []}),
                Value::Null,
            ),
            sentence(
                json!({"begin_time": 0, "end_time": null, "sentence_end": false, "text": "嗯", "words": []}),
                zero.clone(),
            ),
            // 定稿是空的：不交，只把临时文字收起来
            sentence(
                json!({"begin_time": 0, "end_time": 90, "sentence_end": true, "text": "", "words": []}),
                zero.clone(),
            ),
            sentence(
                json!({"begin_time": 90, "end_time": 95, "sentence_end": true, "text": "", "words": []}),
                zero.clone(),
            ),
            sentence(
                json!({"heartbeat": true, "sentence_end": false, "text": "心跳"}),
                Value::Null,
            ),
            sentence(
                json!({"begin_time": 100, "end_time": 900, "sentence_end": true, "text": "测试 API。", "words": words}),
                some.clone(),
            ),
            event(
                "task-finished",
                json!({"output": {}, "usage": {"duration": 5, "input_tokens": 50, "output_tokens": 9}}),
            ),
        ]);
        let (got, fault) = drain(&mut live);
        assert_eq!(fault, None);
        let draft = |start_ms, text: &str| Message::Draft {
            start_ms,
            commit: None,
            text: text.into(),
        };
        let used = |seconds, tokens: [u64; 2]| {
            Message::Used(Used {
                seconds,
                tokens: tokens.map(Some),
            })
        };
        let Message::Sentence(utterance) = &got[3] else {
            panic!("{got:?}");
        };
        assert_eq!((utterance.start_ms, utterance.end_ms), (100, 900));
        assert_eq!(utterance.text, "测试 API。");
        assert_eq!(utterance.words.len(), 2);
        assert_eq!(got[0], draft(Some(0), "嗯"));
        assert_eq!(got[1], used(None, [0, 0]));
        assert_eq!(got[2], draft(None, ""));
        assert_eq!(got[4], used(Some(3.0), [40, 8]));
        assert_eq!(got[5], used(Some(5.0), [50, 9]));
        assert_eq!(got[6], Message::Done);
        assert_eq!(got.len(), 7);
        // 做完以后服务会断开，不当成出错
        live.socket.incoming.push_back(Err(Fault::Disconnected));
        assert_eq!(live.poll(), Ok(None));
    }

    #[test]
    fn a_malformed_final_keeps_its_text() {
        let mut live = opened([
            sentence(
                json!({"begin_time": 100, "end_time": 900, "sentence_end": true, "text": "一", "words": [{"text": "一", "begin_time": 5, "end_time": 1}]}),
                Value::Null,
            ),
            sentence(
                json!({"begin_time": null, "end_time": null, "sentence_end": true, "text": "二"}),
                Value::Null,
            ),
        ]);
        let (got, _) = drain(&mut live);
        let times: Vec<_> = got
            .iter()
            .map(|m| match m {
                Message::Sentence(u) => (u.start_ms, u.end_ms, u.text.as_str(), u.words.len()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(times, [(100, 900, "一", 0), (900, 900, "二", 0)]);
    }

    #[test]
    fn a_repeated_sentence_is_dropped_and_a_late_one_kept() {
        let said = |id: Option<u64>, end: bool, text: &str| {
            let one = json!({"sentence_id": id, "begin_time": 0, "end_time": 900, "sentence_end": end, "text": text});
            sentence(one, Value::Null)
        };
        let mut live = opened([
            // 空的定稿不占号
            said(Some(2), true, ""),
            said(Some(2), true, "乙"),
            said(Some(2), true, "乙"),
            said(Some(2), false, "迟到的临时文字"),
            said(Some(1), true, "甲"),
            said(None, true, "没号"),
            said(None, true, "没号"),
        ]);
        let (got, _) = drain(&mut live);
        let texts: Vec<_> = got
            .iter()
            .map(|m| match m {
                Message::Sentence(u) => u.text.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(texts, ["乙", "甲", "没号", "没号"]);
    }

    #[test]
    fn usage_is_passed_on_as_reported() {
        let usage = |usage| sentence(json!({"sentence_end": false, "text": ""}), usage);
        let mut live = opened([
            usage(json!({"duration": 5, "input_tokens": 60, "output_tokens": 10})),
            usage(json!({"duration": 5, "input_tokens": 60, "output_tokens": 10})),
            usage(json!({"duration": 10, "input_tokens": 120})),
            event("task-finished", json!({"output": {}})),
        ]);
        let used = |seconds, tokens| Message::Used(Used { seconds, tokens });
        assert_eq!(
            drain(&mut live).0,
            [
                used(Some(5.0), [Some(60), Some(10)]),
                used(Some(10.0), [Some(120), None]),
                // 最后没给就照实说没给
                used(None, [None; 2]),
                Message::Done,
            ]
        );
    }

    #[test]
    fn frames_sent() {
        let mut live = opened([]);
        live.socket.full = true;
        assert_eq!(live.send(&[1]), Ok(false));
        assert_eq!(live.finish(), Ok(false));
        live.socket.full = false;
        assert_eq!(live.send(&[1, -2]), Ok(true));
        assert_eq!(live.finish(), Ok(true));
        let sent = &live.socket.sent;
        assert_eq!(sent.len(), 3);
        let run = json_of(&sent[0]);
        assert_eq!(run["header"]["action"], "run-task");
        assert_eq!(run["payload"]["model"], MODEL);
        assert_eq!(
            run["payload"]["parameters"],
            json!({"format": "pcm", "sample_rate": 16000, "heartbeat": true,
                "max_sentence_silence": 800, "language_hints": ["zh"]})
        );
        assert_eq!(sent[1], Frame::binary(vec![1, 0, 0xfe, 0xff]));
        let finish = json_of(&sent[2]);
        assert_eq!(finish["header"]["action"], "finish-task");
        assert_eq!(finish["header"]["task_id"], run["header"]["task_id"]);

        let id = run["header"]["task_id"].as_str().unwrap();
        assert_eq!(id.len(), 36);
        assert_ne!(task_id(), task_id());
    }

    #[test]
    fn task_failed_after_starting_keeps_earlier_messages() {
        let failed = |code: &str, message: &str| json!({"header": {"event": "task-failed", "error_code": code, "error_message": message}});
        let mut live = opened([
            sentence(
                json!({"begin_time": 0, "end_time": 900, "sentence_end": true, "text": "一"}),
                Value::Null,
            ),
            failed("InvalidParameter", "Model not exist."),
        ]);
        let (got, fault) = drain(&mut live);
        assert_eq!(got.len(), 1);
        let Some(Fault::Failed(error)) = fault else {
            panic!("{fault:?}");
        };
        assert_eq!(error.kind(), "service");

        let idle = failed("CLIENT_ERROR", "request timeout after 23 seconds.");
        let Err(Fault::Failed(error)) = opened([idle]).poll() else {
            panic!();
        };
        assert_eq!(error.kind(), "timeout");
        // 没开始就失败，和一直没回音
        let error = Bailian::open(Memory::new([failed("InvalidApiKey", "")]), None, soon());
        assert_eq!(error.err().unwrap().kind(), "auth");
        let error = Bailian::open(Memory::default(), None, Instant::now());
        assert_eq!(error.err().unwrap().kind(), "timeout");
    }

    #[test]
    fn a_whole_task_over_a_real_socket() {
        let server = Server::start(|peer: &mut Peer| {
            let text = |v: Value| Frame::text(v.to_string());
            let run = json_of(&next(peer).unwrap());
            assert_eq!(run["header"]["action"], "run-task");
            peer.send(text(event("task-started", json!({})))).unwrap();
            let mut bytes = 0;
            while let Some(message) = next(peer) {
                match message {
                    Frame::Binary(b) => bytes += b.len(),
                    _ => break,
                }
            }
            let last =
                json!({"begin_time": 0, "end_time": 1000, "sentence_end": true, "text": "完"});
            peer.send(text(sentence(last, Value::Null))).unwrap();
            peer.send(text(event(
                "task-finished",
                json!({"usage": {"duration": 1}}),
            )))
            .unwrap();
            bytes
        });
        let key = Zeroizing::new("sk-test".to_owned());
        let mut live = connect_to(&server.url, &key, None, soon()).unwrap();
        for _ in 0..10 {
            assert_eq!(live.send(&[3; 1_600]), Ok(true));
        }
        assert_eq!(live.finish(), Ok(true));
        let mut got = Vec::new();
        while got.last() != Some(&Message::Done) {
            got.extend(live.poll().unwrap());
        }
        assert_eq!(got.len(), 3);
        live.close();
        assert_eq!(server.join(), 32_000);
    }
}
