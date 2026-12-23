//! 真接口核对：把一段 16 kHz 单声道 WAV 直接推给连接，印出每条消息和墙钟时间。会花钱，手动跑：
//!
//! ```sh
//! ENGINE_STREAM_SERVICE=bailian ENGINE_STREAM_KEY_FILE=… ENGINE_STREAM_WAV=… \
//!   cargo test -p engine-audio --features samples,stream --lib stream::probe -- --ignored --nocapture
//! ```
//!
//! `SERVICE`：`bailian`、`bailian-singapore`、`openai`、`openai-live`。另可给 `ENGINE_STREAM_LANGUAGE`、
//! `ENGINE_STREAM_SPEED`（几倍实时，默认 1）、`ENGINE_STREAM_SECONDS`（只推前几秒）、
//! `ENGINE_STREAM_CUT_MS`（OpenAI 每隔多久提交，默认 10000）。

use std::{
    env,
    time::{Duration, Instant},
};

use engine_core::call::Zeroizing;

use super::{
    OpenAiModel, Service, connect,
    live::{Live, Message},
};
use crate::cloud::Region;

const BLOCK: usize = 1_600;

fn var<T: std::str::FromStr>(name: &str) -> Option<T> {
    env::var(format!("ENGINE_STREAM_{name}")).ok()?.parse().ok()
}

struct Probe {
    live: Box<dyn Live>,
    start: Instant,
    pieces: u64,
    done: bool,
}

impl Probe {
    fn say(&self, what: impl std::fmt::Display) {
        println!("{:8.2} {what}", self.start.elapsed().as_secs_f64());
    }

    fn poll(&mut self) {
        match self.live.poll() {
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
            Ok(Some(message)) => {
                self.pieces += u64::from(matches!(message, Message::Piece { .. }));
                self.done |= message == Message::Done;
                self.say(format_args!("{message:?}"));
            }
            Err(fault) => panic!("连接停了：{fault:?}"),
        }
    }

    /// 没收下就先收发，最多等 30 秒。
    fn until(&mut self, mut step: impl FnMut(&mut dyn Live) -> bool) {
        let start = Instant::now();
        while !step(self.live.as_mut()) {
            assert!(start.elapsed() < Duration::from_secs(30), "一直写不出去");
            self.poll();
        }
    }
}

#[test]
#[ignore = "真接口，会花钱"]
fn real_service() {
    let name: String = var("SERVICE").expect("ENGINE_STREAM_SERVICE");
    let service = match name.as_str() {
        "bailian" => Service::Bailian(Region::Beijing),
        "bailian-singapore" => Service::Bailian(Region::Singapore),
        "openai" => Service::OpenAi(OpenAiModel::Transcribe),
        "openai-live" => Service::OpenAi(OpenAiModel::Live),
        _ => panic!("不认识 {name}"),
    };
    let file: String = var("KEY_FILE").expect("ENGINE_STREAM_KEY_FILE");
    let file = Zeroizing::new(std::fs::read_to_string(file).expect("读不了 Key 文件"));
    let key = file.split_whitespace().find(|w| w.starts_with("sk-"));
    let key = Zeroizing::new(key.expect("没有 Key").to_owned());
    let wav = std::fs::read(var::<String>("WAV").expect("ENGINE_STREAM_WAV")).expect("读不了 WAV");
    let data = wav.windows(4).position(|w| w == b"data").expect("不是 WAV") + 8;
    let pcm: Vec<i16> = wav[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .take(var::<usize>("SECONDS").map_or(usize::MAX, |s| s * 16_000))
        .collect();
    let speed: f64 = var("SPEED").unwrap_or(1.0);
    let cut = var::<usize>("CUT_MS").unwrap_or(10_000) * 16;
    let openai = matches!(service, Service::OpenAi(_));
    let language: Option<String> = var("LANGUAGE");

    let start = Instant::now();
    let live = connect(service, &key, language.as_deref(), Duration::from_secs(10));
    let mut probe = Probe {
        live: live.unwrap_or_else(|e| panic!("连不上：{e}")),
        start,
        pieces: 0,
        done: false,
    };
    probe.say("连好了");
    let begun = Instant::now();
    let (mut commits, mut open) = (0, 0);
    for (i, block) in pcm.chunks(BLOCK).enumerate() {
        let due = (i * BLOCK) as f64 / 16_000.0 / speed;
        while begun.elapsed().as_secs_f64() < due {
            probe.poll();
        }
        probe.until(|live| live.send(block).unwrap());
        open += block.len();
        if openai && (open >= cut || (i + 1) * BLOCK >= pcm.len()) {
            probe.until(|live| live.commit().unwrap());
            commits += 1;
            open = 0;
        }
    }
    probe.until(|live| live.finish().unwrap());
    probe.say("发完了");
    let end = Instant::now();
    while !probe.done && !(openai && probe.pieces == commits) {
        assert!(end.elapsed() < Duration::from_secs(30), "没等齐");
        probe.poll();
    }
    probe.live.close();
    probe.say(format_args!("收齐了，提交 {commits} 次"));
}
