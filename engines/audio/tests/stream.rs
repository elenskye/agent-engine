//! 真模型：把一段 WAV 照实时推给本机会话，和整份文件转写比。只看数字，手动跑：
//!
//! `STREAM_WAV=a.wav STREAM_OUT=/tmp/a cargo test --release -p engine-audio --features stream,local-sensevoice
//! --test stream -- --ignored --nocapture`，写出 `/tmp/a.stream.txt` 和 `/tmp/a.file.txt`。
#![cfg(all(target_os = "macos", feature = "stream", feature = "local-sensevoice"))]

use std::{
    cell::Cell,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use engine_audio::{
    Cancel, Error,
    backend::{Backend, Identity, Raw, Request},
    decode,
    local::{self, SenseVoice},
    merge::merge,
    pcm::{Memory, Pcm},
    plan::{self, Params},
    stream::{End, Options, Poll, Session},
    time::{Origin, RATE},
    transcript::Segment,
    vad,
};

/// 记下认了几次、一共多久。
struct Timed {
    inner: SenseVoice,
    spent: Rc<Cell<(u32, Duration)>>,
}

impl Backend for Timed {
    fn prepare(&mut self) -> Result<(), Error> {
        self.inner.prepare()
    }
    fn identity(&self) -> &Identity {
        self.inner.identity()
    }
    fn transcribe(&mut self, request: &Request<'_>) -> Result<Raw, Error> {
        let start = Instant::now();
        let raw = self.inner.transcribe(request);
        let (n, spent) = self.spent.get();
        self.spent.set((n + 1, spent + start.elapsed()));
        raw
    }
}

fn read(path: &Path) -> Vec<i16> {
    let mut pcm = decode::open(path, 1, &Cancel::new()).unwrap();
    let (mut all, mut block) = (vec![], vec![0; 65_536]);
    loop {
        match pcm.read(&mut block).unwrap() {
            0 => return all,
            n => all.extend_from_slice(&block[..n]),
        }
    }
}

fn whole_file(pcm: &[i16]) -> Vec<Segment> {
    let cancel = Cancel::new();
    let mut backend = SenseVoice::new(local::dir()).unwrap();
    let activity = vad::scan(
        &mut Memory::new(pcm, Origin::ZERO),
        u64::MAX,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let plan = plan::build(
        &activity,
        vad::NAME,
        Origin::ZERO,
        [0, activity.frames],
        backend.identity().max_piece,
        &Params::DEFAULT,
    );
    let done: Vec<_> = plan
        .pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| {
            let [start, end] = piece.frames.map(|f| f as usize);
            backend
                .transcribe(&Request {
                    index,
                    pcm: &pcm[start..end],
                    language: None,
                    cancel: &cancel,
                })
                .unwrap()
        })
        .collect();
    merge(&plan, &done, backend.identity().precision).segments
}

fn text(segments: &[Segment]) -> String {
    segments.iter().map(|s| format!("{}\n", s.text)).collect()
}

#[test]
#[ignore = "需要本机动态库、模型和真录音"]
fn real_model_live() {
    let wav = std::env::var_os("STREAM_WAV").expect("STREAM_WAV 指一段录音");
    let out = std::env::var("STREAM_OUT").expect("STREAM_OUT 是输出文件的前缀");
    let pcm = read(Path::new(&wav));
    let seconds = |samples: usize| samples as f64 / f64::from(RATE);

    let spent = Rc::new(Cell::default());
    let backend = Timed {
        inner: SenseVoice::new(local::dir()).unwrap(),
        spent: spent.clone(),
    };
    let start = Instant::now();
    let mut session = Session::local(Box::new(backend), Options::default(), Cancel::new()).unwrap();
    println!("开会话 {:?}", start.elapsed());
    spent.set((0, Duration::ZERO));
    let (mut drafts, mut late, mut pushed) = (0, vec![], 0);
    for block in pcm.chunks(RATE as usize / 10) {
        session.push(block).unwrap();
        pushed += block.len();
        loop {
            match session.poll() {
                Poll::Final(s) => {
                    let delay = seconds(pushed) - s.end_ms as f64 / 1000.0;
                    println!("{:7.1} +{delay:4.1} {}", s.end_ms as f64 / 1000.0, s.text);
                    late.push(delay);
                }
                Poll::Draft { text, .. } => drafts += usize::from(!text.is_empty()),
                Poll::Pending => break,
                Poll::Ended => panic!("中途停了"),
            }
        }
    }
    let done = session.finish();
    assert_eq!(done.end, End::Completed);
    assert_eq!(done.gaps, Vec::<[u64; 2]>::new());
    late.sort_by(f64::total_cmp);
    let (calls, took) = spent.get();
    println!(
        "定稿 {} 段；临时文字 {drafts} 次；延迟 中位 {:.1} 九成 {:.1} 最长 {:.1} 秒；认了 {calls} 次共 {took:.1?}，占 {:.1}%；语言 {:?}",
        done.segments.len(),
        late[late.len() / 2],
        late[late.len() * 9 / 10],
        late[late.len() - 1],
        took.as_secs_f64() / seconds(pcm.len()) * 100.0,
        done.language,
    );
    std::fs::write(format!("{out}.stream.txt"), text(&done.segments)).unwrap();
    std::fs::write(format!("{out}.file.txt"), text(&whole_file(&pcm))).unwrap();
}
