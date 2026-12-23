//! OpenAI 实时转写：只认我们的提交，不用服务断句。提交按先后对上 `item_id`，结果按 `item_id` 回来、先后不保证。

use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use engine_core::call::Zeroizing;
use serde_json::{Value, json};
use tungstenite::Message as Frame;

use super::{
    OpenAiModel,
    live::{Fault, Live, Message},
    resample::Resampler,
    socket::{Net, Socket, garbled, refused, wait},
};
use crate::{
    Error,
    cloud::{classify::Provider, parse::parse_non_neg_seconds},
};

const URL: &str = "wss://api.openai.com/v1/realtime?intent=transcription";
/// 积到约 2 秒音频（24 kHz，Base64 后）就不再收。
const LIMIT: u64 = 2 * 2 * 24_000 / 3 * 4;

pub(super) fn connect(
    model: OpenAiModel,
    key: &Zeroizing<String>,
    language: Option<&str>,
    deadline: Instant,
) -> Result<OpenAi<Net>, Error> {
    connect_to(URL, model, key, language, deadline)
}

fn connect_to(
    url: &str,
    model: OpenAiModel,
    key: &Zeroizing<String>,
    language: Option<&str>,
    deadline: Instant,
) -> Result<OpenAi<Net>, Error> {
    let net = Net::connect(Provider::OpenAi, url, key, LIMIT, deadline)?;
    OpenAi::open(net, model, language, deadline)
}

pub(super) struct OpenAi<S> {
    socket: S,
    resampler: Resampler,
    ready: VecDeque<Message>,
    /// 一共提交了几次。
    commits: u64,
    /// 提交了、服务还没回 `committed` 的有几次；它们是最后这几次。
    pending: u64,
    items: HashMap<String, Item>,
}

/// 服务那头的一片。
#[derive(Default)]
struct Item {
    /// 第几次提交；`sure` 之前是猜的，只用来出临时文字。
    commit: Option<u64>,
    sure: bool,
    /// 增量攒起来的全文。
    draft: String,
    done: bool,
    /// 比 `committed` 先到的结果。
    early: Option<Outcome>,
}

struct Outcome {
    text: Option<String>,
    language: Option<String>,
    seconds: Option<f64>,
}

impl<S: Socket> OpenAi<S> {
    fn open(
        mut socket: S,
        model: OpenAiModel,
        language: Option<&str>,
        deadline: Instant,
    ) -> Result<Self, Error> {
        let mut transcription = json!({"model": match model {
            OpenAiModel::Transcribe => "gpt-transcribe",
            OpenAiModel::Live => "gpt-live-transcribe",
        }});
        if let Some(language) = language {
            transcription["languages"] = json!([language]);
        }
        let update = json!({"type": "session.update", "session": {
            "type": "transcription",
            "audio": {"input": {
                "format": {"type": "audio/pcm", "rate": 24_000},
                "transcription": transcription,
                "turn_detection": null,
            }},
        }});
        socket.send(Frame::text(update.to_string()));
        wait(deadline, || match socket.poll()? {
            None => Ok(false),
            Some(text) => {
                let event = parse(&text)?;
                if event["type"] == "error" {
                    return Err(failed(&event));
                }
                Ok(event["type"] == "session.updated")
            }
        })?;
        Ok(Self {
            socket,
            resampler: Resampler::new(),
            ready: VecDeque::new(),
            commits: 0,
            pending: 0,
            items: HashMap::new(),
        })
    }

    fn append(&mut self, pcm: &[i16]) {
        if !pcm.is_empty() {
            let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            let append =
                json!({"type": "input_audio_buffer.append", "audio": STANDARD.encode(bytes)});
            self.socket.send(Frame::text(append.to_string()));
        }
    }

    /// 服务按先后处理提交，回的 `committed` 和「空的提交」也照这个先后。
    fn acknowledged(&mut self) -> Option<u64> {
        let commit = self.commits - self.pending;
        self.pending = self.pending.checked_sub(1)?;
        Some(commit)
    }

    fn event(&mut self, event: &Value) -> Result<(), Fault> {
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "error" {
            // 太短的一片，连接照用
            if event["error"]["code"] != "input_audio_buffer_commit_empty" {
                return Err(failed(event));
            }
            if let Some(commit) = self.acknowledged() {
                self.ready.push_back(Message::Piece {
                    commit,
                    text: Some(String::new()),
                    language: None,
                    seconds: None,
                });
            }
            return Ok(());
        }
        let Some(id) = event["item_id"].as_str() else {
            return Ok(());
        };
        if kind == "input_audio_buffer.committed" {
            // 重复来的：再数一次，后面的全错位
            if self.items.get(id).is_some_and(|item| item.sure) {
                return Ok(());
            }
            let Some(commit) = self.acknowledged() else {
                return Ok(());
            };
            let item = self.items.entry(id.to_owned()).or_default();
            // 猜对了的已经出过
            let shown = item.commit == Some(commit);
            item.commit = Some(commit);
            item.sure = true;
            if let Some(outcome) = item.early.take() {
                self.ready.push_back(piece(commit, outcome));
            } else if !shown {
                self.ready.extend(draft(item));
            }
            return Ok(());
        }
        let Some(what) = kind.strip_prefix("conversation.item.input_audio_transcription.") else {
            return Ok(());
        };
        let next = (self.pending == 0).then_some(self.commits);
        let item = self.items.entry(id.to_owned()).or_default();
        if item.done {
            return Ok(());
        }
        let outcome = match what {
            "delta" => {
                item.draft
                    .push_str(event["delta"].as_str().unwrap_or_default());
                // 提交都有回音了，还没见过的一片就是正在攒的下一次
                item.commit = item.commit.or(next);
                self.ready.extend(draft(item));
                return Ok(());
            }
            "completed" => Outcome {
                // 全文缺了就用增量攒的
                text: event["transcript"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| Some(item.draft.clone()).filter(|d| !d.trim().is_empty())),
                language: event["languages"][0]["code"]
                    .as_str()
                    .filter(|code| !code.is_empty())
                    .map(str::to_owned),
                seconds: parse_non_neg_seconds(&event["usage"]["seconds"]),
            },
            "failed" => Outcome {
                text: None,
                language: None,
                seconds: parse_non_neg_seconds(&event["usage"]["seconds"]),
            },
            _ => return Ok(()),
        };
        item.done = true;
        item.draft = String::new();
        match item.commit.filter(|_| item.sure) {
            Some(commit) => self.ready.push_back(piece(commit, outcome)),
            None => item.early = Some(outcome),
        }
        Ok(())
    }
}

impl<S: Socket> Live for OpenAi<S> {
    fn send(&mut self, pcm: &[i16]) -> Result<bool, Fault> {
        if !self.socket.ready() {
            return Ok(false);
        }
        let pcm = self.resampler.push(pcm);
        self.append(&pcm);
        Ok(true)
    }

    fn commit(&mut self) -> Result<bool, Fault> {
        if !self.socket.ready() {
            return Ok(false);
        }
        let tail = self.resampler.finish();
        self.append(&tail);
        self.socket
            .send(Frame::text(r#"{"type":"input_audio_buffer.commit"}"#));
        self.commits += 1;
        self.pending += 1;
        Ok(true)
    }

    fn finish(&mut self) -> Result<bool, Fault> {
        Ok(true)
    }

    fn poll(&mut self) -> Result<Option<Message>, Fault> {
        while self.ready.is_empty() {
            let Some(text) = self.socket.poll()? else {
                break;
            };
            self.event(&parse(&text)?)?;
        }
        Ok(self.ready.pop_front())
    }

    fn close(&mut self) {
        self.socket.close();
    }
}

fn draft(item: &Item) -> Option<Message> {
    let text = item.draft.trim();
    (item.commit.is_some() && !text.is_empty()).then(|| Message::Draft {
        start_ms: None,
        commit: item.commit,
        text: text.to_owned(),
    })
}

fn piece(commit: u64, outcome: Outcome) -> Message {
    Message::Piece {
        commit,
        text: outcome.text,
        language: outcome.language,
        seconds: outcome.seconds,
    }
}

fn parse(text: &str) -> Result<Value, Fault> {
    serde_json::from_str(text).map_err(|_| garbled())
}

fn failed(event: &Value) -> Fault {
    let error = &event["error"];
    let code = error["code"].as_str().or(error["type"].as_str());
    Fault::Failed(refused(Provider::OpenAi, code.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::stream::fake::{Memory, Peer, Server, next};

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    fn opened(then: impl IntoIterator<Item = Value>) -> OpenAi<Memory> {
        let start = [
            json!({"type": "session.created"}),
            json!({"type": "session.updated"}),
        ];
        let socket = Memory::new(start.into_iter().chain(then));
        OpenAi::open(socket, OpenAiModel::Transcribe, Some("en"), soon()).unwrap()
    }

    fn committed(id: &str) -> Value {
        json!({"type": "input_audio_buffer.committed", "item_id": id})
    }

    fn transcription(what: &str, id: &str, mut more: Value) -> Value {
        more["type"] = format!("conversation.item.input_audio_transcription.{what}").into();
        more["item_id"] = id.into();
        more
    }

    fn delta(id: &str, text: &str) -> Value {
        transcription("delta", id, json!({"delta": text}))
    }

    fn completed(id: &str, text: &str) -> Value {
        let more =
            json!({"transcript": text, "languages": [{"code": "en"}], "usage": {"seconds": 2}});
        transcription("completed", id, more)
    }

    fn error(code: &str) -> Value {
        json!({"type": "error", "error": {"code": code, "type": "invalid_request_error"}})
    }

    fn feed(live: &mut OpenAi<Memory>, events: impl IntoIterator<Item = Value>) -> Vec<Message> {
        let events = events.into_iter().map(|v| Ok(v.to_string()));
        live.socket.incoming.extend(events);
        std::iter::from_fn(|| live.poll().unwrap()).collect()
    }

    fn text(commit: u64, text: &str) -> Message {
        Message::Piece {
            commit,
            text: Some(text.into()),
            language: Some("en".into()),
            seconds: Some(2.0),
        }
    }

    fn drafted(commit: u64, text: &str) -> Message {
        Message::Draft {
            start_ms: None,
            commit: Some(commit),
            text: text.into(),
        }
    }

    #[test]
    fn results_out_of_order_repeated_failed_and_early() {
        let mut live = opened([]);
        for _ in 0..4 {
            live.send(&[0; 1_600]).unwrap();
            assert_eq!(live.commit(), Ok(true));
        }
        let got = feed(
            &mut live,
            [
                committed("a"),
                // 比自己的 `committed` 先到
                completed("b", "乙"),
                committed("b"),
                committed("c"),
                completed("c", "丙"),
                completed("c", "丙又来"),
                delta("c", "迟到"),
                transcription("failed", "a", json!({"error": {"code": "x"}})),
                committed("d"),
                // 没给全文，用攒的
                delta("d", " 丁"),
                transcription("completed", "d", json!({})),
            ],
        );
        let none = |commit, text: Option<&str>| Message::Piece {
            commit,
            text: text.map(str::to_owned),
            language: None,
            seconds: None,
        };
        assert_eq!(
            got,
            [
                text(1, "乙"),
                text(2, "丙"),
                none(0, None),
                drafted(3, "丁"),
                none(3, Some(" 丁")),
            ]
        );
    }

    #[test]
    fn a_repeated_committed_does_not_shift_the_rest() {
        let mut live = opened([]);
        for _ in 0..2 {
            live.send(&[0; 1_600]).unwrap();
            live.commit().unwrap();
        }
        let got = feed(
            &mut live,
            [
                committed("a"),
                committed("a"),
                committed("b"),
                completed("b", "乙"),
                completed("a", "甲"),
            ],
        );
        assert_eq!(got, [text(1, "乙"), text(0, "甲")]);
    }

    #[test]
    fn live_deltas_belong_to_the_next_commit() {
        let mut live = opened([]);
        live.send(&[0; 1_600]).unwrap();
        // 还没提交就来
        let got = feed(
            &mut live,
            [delta("a", " "), delta("a", " Last"), delta("a", " time")],
        );
        assert_eq!(got, [drafted(0, "Last"), drafted(0, "Last time")]);
        live.commit().unwrap();
        live.send(&[0; 1_600]).unwrap();
        // 还不知道第 0 次提交是哪片：新的一片先攒着
        assert_eq!(feed(&mut live, [delta("b", "It's")]), []);
        assert_eq!(feed(&mut live, [committed("a")]), []);
        assert_eq!(
            feed(&mut live, [delta("b", " with")]),
            [drafted(1, "It's with")]
        );
        assert_eq!(
            feed(&mut live, [completed("a", "Last time")]),
            [text(0, "Last time")]
        );
        // 攒着的一片在 `committed` 时才知道是哪次
        live.commit().unwrap();
        live.commit().unwrap();
        assert_eq!(feed(&mut live, [committed("b"), delta("c", "三")]), []);
        assert_eq!(feed(&mut live, [committed("c")]), [drafted(2, "三")]);
    }

    #[test]
    fn an_empty_commit_is_that_commit_and_other_errors_end_it() {
        let mut live = opened([]);
        for _ in 0..3 {
            live.commit().unwrap();
        }
        let got = feed(
            &mut live,
            [
                committed("a"),
                error("input_audio_buffer_commit_empty"),
                committed("c"),
                completed("c", "丙"),
                completed("a", "甲"),
                error("input_audio_buffer_commit_empty"),
            ],
        );
        let empty = Message::Piece {
            commit: 1,
            text: Some(String::new()),
            language: None,
            seconds: None,
        };
        assert_eq!(got, [empty, text(2, "丙"), text(0, "甲")]);

        for (code, kind) in [
            ("session_expired", "timeout"),
            ("insufficient_quota", "quota"),
            ("something_new", "service"),
        ] {
            let Err(Fault::Failed(e)) = opened([error(code)]).poll() else {
                panic!();
            };
            assert_eq!(e.kind(), kind);
        }
        let refused = |events: Vec<Value>| {
            OpenAi::open(Memory::new(events), OpenAiModel::Live, None, soon())
                .err()
                .unwrap()
        };
        let created = json!({"type": "session.created"});
        assert_eq!(refused(vec![error("invalid_api_key")]).kind(), "auth");
        assert_eq!(
            refused(vec![created, error("model_not_found")]).kind(),
            "service"
        );
    }

    #[test]
    fn frames_sent() {
        let mut live = opened([]);
        live.socket.full = true;
        assert_eq!(live.send(&[9; 160]), Ok(false));
        assert_eq!(live.commit(), Ok(false));
        live.socket.full = false;
        for _ in 0..2 {
            for _ in 0..10 {
                assert_eq!(live.send(&[1_000; 160]), Ok(true));
            }
            assert_eq!(live.commit(), Ok(true));
        }
        let sent: Vec<Value> = live
            .socket
            .sent
            .iter()
            .map(|f| serde_json::from_str(f.to_text().unwrap()).unwrap())
            .collect();
        let input = &sent[0]["session"]["audio"]["input"];
        assert_eq!(sent[0]["type"], "session.update");
        assert_eq!(sent[0]["session"]["type"], "transcription");
        assert_eq!(input["format"], json!({"type": "audio/pcm", "rate": 24000}));
        assert_eq!(
            input["transcription"],
            json!({"model": "gpt-transcribe", "languages": ["en"]})
        );
        assert!(input.as_object().unwrap()["turn_detection"].is_null());
        // 每片 100 毫秒，尾巴在提交前冲出来；没收下的那块不进滤波器
        let pieces: Vec<&[Value]> = sent[1..]
            .split_inclusive(|v| v["type"] == "input_audio_buffer.commit")
            .collect();
        assert_eq!(pieces.len(), 2);
        let audio = |piece: &[Value]| -> Vec<u8> {
            piece
                .iter()
                .filter_map(|v| v["audio"].as_str())
                .flat_map(|a| STANDARD.decode(a).unwrap())
                .collect()
        };
        assert_eq!(audio(pieces[0]).len(), 2 * 2_400);
        assert_eq!(audio(pieces[0]), audio(pieces[1]));
    }

    #[test]
    fn a_whole_piece_over_a_real_socket() {
        let server = Server::start(|peer: &mut Peer| {
            let send = |peer: &mut Peer, v: Value| peer.send(Frame::text(v.to_string())).unwrap();
            send(peer, json!({"type": "session.created"}));
            next(peer).unwrap();
            send(peer, json!({"type": "session.updated"}));
            while !next(peer).unwrap().to_text().unwrap().contains(".commit") {}
            peer.send(Frame::Ping(b"p"[..].into())).unwrap();
            send(peer, committed("a"));
            send(peer, completed("a", "完"));
            next(peer).is_none()
        });
        let key = Zeroizing::new("sk-test".to_owned());
        let mut live =
            connect_to(&server.url, OpenAiModel::Transcribe, &key, None, soon()).unwrap();
        live.send(&[0; 1_600]).unwrap();
        live.commit().unwrap();
        let got = loop {
            if let Some(message) = live.poll().unwrap() {
                break message;
            }
        };
        assert_eq!(got, text(0, "完"));
        live.close();
        assert!(live.poll().is_err());
        assert!(server.join());
    }
}
