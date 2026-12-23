//! 切片计划：从有声概率排出交给后端的片（`docs/design.md` §4.2）。纯逻辑，各平台都能用。

use serde::{Deserialize, Serialize};

use crate::time::{FRAMES_PER_MS, Frame, Origin};

/// 计划的格式和排法的版本；读不懂的旧计划就新建一版稿。
pub const VERSION: u32 = 1;

/// 两段话（垫边以前）隔得比这久就分成两片：静音不送去识别，按时长收费的也不为它花钱。
const MAX_GAP: Frame = 10_000 * FRAMES_PER_MS;

/// 整条音轨每 `hop` 帧一个有声概率（0–1），从第 0 帧起。
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub hop: u32,
    pub voice: Vec<f32>,
    /// 音轨一共几帧（最后不满一个 `hop` 的也算）。
    pub frames: Frame,
}

/// 语音段和切点的参数。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Params {
    pub on: f32,
    pub off: f32,
    pub min_silence_ms: u32,
    pub min_speech_ms: u32,
    pub pad_ms: u32,
}

/// 帧号都是整条音轨的，不因为只转一段另起 0。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub version: u32,
    /// 用的哪种语音检测和它的版本。
    pub vad: String,
    pub params: Params,
    pub origin: Origin,
    pub range: [Frame; 2],
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// 交给后端的一段，强切的含重叠。
    pub frames: [Frame; 2],
    /// 左、右边是强切时的切点（重叠的中点）；在静音处切的是 `None`。
    pub cut: [Option<Frame>; 2],
    /// 片里的语音段；句尾不许超过它。
    pub speech: Vec<[Frame; 2]>,
}

impl Params {
    /// 照真录音比出来的（`docs/decisions.md`「语音检测」）。
    pub const DEFAULT: Self = Self {
        on: 0.5,
        off: 0.25,
        min_silence_ms: 240,
        min_speech_ms: 192,
        pad_ms: 320,
    };
}

pub fn build(
    activity: &Activity,
    vad: &str,
    origin: Origin,
    range: [Frame; 2],
    max_piece: Option<Frame>,
    params: &Params,
) -> Plan {
    let range = range.map(|f| f.min(activity.frames));
    let mut plan = Plan {
        version: VERSION,
        vad: vad.into(),
        params: *params,
        origin,
        range,
        pieces: Vec::new(),
    };
    if range[0] >= range[1] {
        return plan;
    }
    let (mut speech, gaps) = speech_ranges(activity, range, params);
    if speech.is_empty() {
        return plan;
    }
    let Some(max_piece) = max_piece else {
        plan.pieces.push(Piece {
            frames: range,
            cut: [None, None],
            speech,
        });
        return plan;
    };
    if max_piece == 0 {
        return plan;
    }
    // 极短的片放不下整秒重叠时，按片长缩小重叠，保证向前推进。
    let half = if max_piece > 2 * FRAMES_PER_MS * 500 {
        FRAMES_PER_MS * 500
    } else {
        max_piece / 4
    };
    let mut i = 0;
    let mut left = None;
    while i < speech.len() {
        let start = speech[i][0];
        let limit = start.saturating_add(max_piece);
        if speech[i][1] > limit {
            let earliest = (start + max_piece / 2)
                .max(start + half + 1)
                .min(limit - half);
            let cut = quiet_cut(activity, earliest, limit - half);
            let end = cut + half;
            plan.pieces.push(Piece {
                frames: [start, end],
                cut: [left, Some(cut)],
                speech: vec![[start, end]],
            });
            speech[i][0] = cut - half;
            left = Some(cut);
        } else {
            let first = i;
            i += 1;
            while i < speech.len() && speech[i][1] <= limit && gaps[i] <= MAX_GAP {
                i += 1;
            }
            plan.pieces.push(Piece {
                frames: [start, speech[i - 1][1]],
                cut: [left, None],
                speech: speech[first..i].to_vec(),
            });
            left = None;
        }
    }
    plan
}

/// 垫好边的语音段，和垫边以前每段离前一段多远（头一段是 0）。
fn speech_ranges(
    activity: &Activity,
    range: [Frame; 2],
    params: &Params,
) -> (Vec<[Frame; 2]>, Vec<Frame>) {
    let hop = Frame::from(activity.hop.max(1));
    let silence = Frame::from(params.min_silence_ms) * FRAMES_PER_MS;
    let min_speech = Frame::from(params.min_speech_ms) * FRAMES_PER_MS;
    let pad = Frame::from(params.pad_ms) * FRAMES_PER_MS;
    let mut speech: Vec<[Frame; 2]> = Vec::new();
    let mut active = None;
    for (i, &p) in activity.voice.iter().enumerate() {
        let start = i as Frame * hop;
        if start >= activity.frames {
            break;
        }
        if let Some(open) = active {
            if p < params.off {
                speech.push([open, start]);
                active = None;
            }
        } else if p >= params.on {
            if speech.last().is_some_and(|s| start - s[1] < silence) {
                active = speech.pop().map(|s| s[0]);
            } else {
                active = Some(start);
            }
        }
    }
    if let Some(open) = active {
        speech.push([open, activity.frames]);
    }
    speech.retain(|s| s[1] - s[0] >= min_speech && s[0] < range[1] && s[1] > range[0]);
    for s in &mut speech {
        s[0] = s[0].max(range[0]);
        s[1] = s[1].min(range[1]);
    }
    let gaps = (0..speech.len())
        .map(|i| i.checked_sub(1).map_or(0, |p| speech[i][0] - speech[p][1]))
        .collect();
    for i in 0..speech.len() {
        let start = speech[i][0];
        let end = speech[i][1];
        speech[i][0] = start.saturating_sub(pad).max(range[0]);
        if i > 0 {
            speech[i][0] = speech[i][0].max(speech[i - 1][1]);
        }
        speech[i][1] = (end + pad).min(range[1]);
        if let Some(next) = speech.get(i + 1) {
            speech[i][1] = speech[i][1].min(end + (next[0] - end) / 2);
        }
    }
    (speech, gaps)
}

// 在后一半找三格平均概率最低的位置，同分取最靠后的，少切几片。
pub(crate) fn quiet_cut(activity: &Activity, earliest: Frame, latest: Frame) -> Frame {
    let hop = Frame::from(activity.hop.max(1));
    let mut best = latest;
    let mut lowest = f32::INFINITY;
    for frame in (earliest.div_ceil(hop)..=latest / hop).rev() {
        let i = frame as usize;
        let from = i.saturating_sub(1);
        let to = (i + 2).min(activity.voice.len());
        if from >= to {
            continue;
        }
        let score = activity.voice[from..to].iter().sum::<f32>() / (to - from) as f32;
        if score < lowest {
            best = frame * hop;
            lowest = score;
        }
    }
    // 上限不必正好在概率格子的边界。
    if best == latest / hop * hop {
        latest
    } else {
        best
    }
}

pub fn long_file(origin: Origin, range: [Frame; 2]) -> Plan {
    Plan {
        version: VERSION,
        vad: "none".into(),
        params: Params::DEFAULT,
        origin,
        range,
        pieces: (range[0] < range[1])
            .then(|| Piece {
                frames: range,
                cut: [None, None],
                speech: vec![],
            })
            .into_iter()
            .collect(),
    }
}
