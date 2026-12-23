//! 模拟的实时服务：[`FakeLive`] 不联网、照脚本回话、不记账；测试里另有一个真的本机 WebSocket 小服务。

use std::collections::VecDeque;

use super::live::{Fault, Live, Message, Used};
use crate::{Error, backend::Utterance};

/// 什么时候回这一条。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// 收到这么多帧（16 kHz）音频以后。
    Frames(u64),
    /// 收到这么多次提交以后。
    Commits(u64),
    /// 收到结束指令以后；OpenAI 没有这种指令，会话不会等它。
    Finish,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Draft {
        start_ms: Option<u64>,
        commit: Option<u64>,
        text: String,
    },
    /// 百炼的一句定稿。
    Sentence(Utterance),
    /// OpenAI 一次提交的结果，第几次从 0 数。
    Piece {
        commit: u64,
        text: Option<String>,
        language: Option<String>,
        seconds: Option<f64>,
    },
    Used {
        seconds: f64,
        tokens: Option<[u64; 2]>,
    },
    Done,
    Disconnect,
    Fail(Error),
}

/// 照先后回话：前一条没到时候，后面的也等着。
#[derive(Debug)]
pub struct FakeLive {
    script: VecDeque<(When, Reply)>,
    frames: u64,
    commits: u64,
    finished: bool,
    closed: bool,
}

impl FakeLive {
    pub fn new(script: impl IntoIterator<Item = (When, Reply)>) -> Self {
        Self {
            script: script.into_iter().collect(),
            frames: 0,
            commits: 0,
            finished: false,
            closed: false,
        }
    }
}

impl Live for FakeLive {
    fn send(&mut self, pcm: &[i16]) -> Result<bool, Fault> {
        self.frames += pcm.len() as u64;
        Ok(true)
    }

    fn commit(&mut self) -> Result<bool, Fault> {
        self.commits += 1;
        Ok(true)
    }

    fn finish(&mut self) -> Result<bool, Fault> {
        self.finished = true;
        Ok(true)
    }

    fn poll(&mut self) -> Result<Option<Message>, Fault> {
        if self.closed {
            return Err(Fault::Disconnected);
        }
        let due = |when: &When| match *when {
            When::Frames(n) => self.frames >= n,
            When::Commits(n) => self.commits >= n,
            When::Finish => self.finished,
        };
        let Some((_, reply)) = self.script.pop_front_if(|(when, _)| due(when)) else {
            return Ok(None);
        };
        Ok(Some(match reply {
            Reply::Draft {
                start_ms,
                commit,
                text,
            } => Message::Draft {
                start_ms,
                commit,
                text,
            },
            Reply::Sentence(utterance) => Message::Sentence(utterance),
            Reply::Piece {
                commit,
                text,
                language,
                seconds,
            } => Message::Piece {
                commit,
                text,
                language,
                seconds,
            },
            Reply::Used { seconds, tokens } => Message::Used(Used {
                seconds: Some(seconds),
                tokens: tokens.map_or([None; 2], |t| t.map(Some)),
            }),
            Reply::Done => Message::Done,
            Reply::Disconnect => {
                self.closed = true;
                return Err(Fault::Disconnected);
            }
            Reply::Fail(error) => {
                self.closed = true;
                return Err(Fault::Failed(error));
            }
        }))
    }

    fn close(&mut self) {
        self.closed = true;
    }
}

#[cfg(test)]
pub(super) use server::{Memory, Peer, Server, next};

#[cfg(test)]
mod server {
    use std::{
        collections::VecDeque,
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        thread::JoinHandle,
        time::Duration,
    };

    use tungstenite::{Message, WebSocket};

    use crate::stream::{live::Fault, socket::Socket};

    /// 只在内存里的 [`Socket`]，单测协议用。
    #[derive(Default)]
    pub struct Memory {
        pub incoming: VecDeque<Result<String, Fault>>,
        pub sent: Vec<Message>,
        pub full: bool,
    }

    impl Memory {
        pub fn new<S: ToString>(incoming: impl IntoIterator<Item = S>) -> Self {
            Self {
                incoming: incoming.into_iter().map(|s| Ok(s.to_string())).collect(),
                ..Self::default()
            }
        }
    }

    impl Socket for Memory {
        fn ready(&mut self) -> bool {
            !self.full
        }

        fn send(&mut self, frame: Message) {
            self.sent.push(frame);
        }

        fn poll(&mut self) -> Result<Option<String>, Fault> {
            self.incoming.pop_front().transpose()
        }

        fn close(&mut self) {}
    }

    pub type Peer = WebSocket<TcpStream>;

    /// `127.0.0.1` 上的一个线程，只接一个连接，`act` 是脚本。
    pub struct Server<T> {
        pub url: String,
        thread: JoinHandle<T>,
    }

    impl<T: Send + 'static> Server<T> {
        /// 拿到刚连上、还没握手的 TCP。
        pub fn raw(act: impl FnOnce(TcpStream) -> T + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("ws://{}/test", listener.local_addr().unwrap());
            let thread = std::thread::spawn(move || {
                let (tcp, _) = listener.accept().unwrap();
                // 测试写错了也不会一直挂着
                tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                tcp.set_write_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                act(tcp)
            });
            Self { url, thread }
        }

        pub fn start(act: impl FnOnce(&mut Peer) -> T + Send + 'static) -> Self {
            Self::raw(|tcp| act(&mut tungstenite::accept(tcp).unwrap()))
        }

        pub fn join(self) -> T {
            self.thread.join().unwrap()
        }
    }

    impl Server<()> {
        /// 握手就拒绝。
        pub fn refuse(status: &'static str, body: &'static str) -> Self {
            Self::raw(move |mut tcp| {
                let _ = tcp.read(&mut [0; 4096]);
                write!(
                    tcp,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            })
        }
    }

    /// 等下一条不是 Ping、Pong 的；连接断了是 `None`。
    pub fn next(peer: &mut Peer) -> Option<Message> {
        loop {
            match peer.read() {
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(message) => return Some(message),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_live_follows_its_script() {
        let piece = |commit| Reply::Piece {
            commit,
            text: Some(format!("第 {commit} 片")),
            language: None,
            seconds: Some(1.0),
        };
        let mut live = FakeLive::new([
            (When::Frames(100), piece(1)),
            (When::Commits(1), piece(0)),
            (When::Finish, Reply::Disconnect),
        ]);
        assert_eq!(live.poll(), Ok(None));
        live.commit().unwrap();
        assert_eq!(live.poll(), Ok(None));
        live.send(&[0; 100]).unwrap();
        assert!(matches!(
            live.poll(),
            Ok(Some(Message::Piece { commit: 1, .. }))
        ));
        assert!(matches!(
            live.poll(),
            Ok(Some(Message::Piece { commit: 0, .. }))
        ));
        assert_eq!(live.poll(), Ok(None));
        live.finish().unwrap();
        assert_eq!(live.poll(), Err(Fault::Disconnected));
        assert_eq!(live.poll(), Err(Fault::Disconnected));
    }
}
