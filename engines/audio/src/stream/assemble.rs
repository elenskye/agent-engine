//! 一片片结果 → 定稿的段。断句、接缝全交给 `merge::merge`，这里只管什么时候合并、哪些是新的。

use crate::{
    backend::Raw,
    merge::merge,
    plan::{self, Params, Piece, Plan},
    time::Origin,
    transcript::{Precision, Segment},
};

pub(crate) struct Assembler {
    precision: Precision,
    /// 上一个静音切点以来的各片，和各片的结果。
    plan: Plan,
    done: Vec<Raw>,
    /// 这几片合并出来的，前几段已经交了。
    given: usize,
    count: u32,
}

impl Assembler {
    pub fn new(precision: Precision, start_ms: u64) -> Self {
        Self {
            precision,
            plan: Plan {
                version: plan::VERSION,
                vad: String::new(),
                params: Params::DEFAULT,
                origin: Origin {
                    num: start_ms as i64,
                    den: 1000,
                },
                range: [0, 0],
                pieces: vec![],
            },
            done: vec![],
            given: 0,
            count: 0,
        }
    }

    pub fn origin(&self) -> Origin {
        self.plan.origin
    }

    /// 按先后加一片，交回新定下来的段。
    pub fn add(&mut self, piece: Piece, raw: Raw) -> Vec<Segment> {
        let right = piece.cut[1];
        self.plan.pieces.push(piece);
        self.done.push(raw);
        let Some(cut) = right else {
            return self.flush();
        };
        // 后一片还没来，切点附近的字还会变：补一片没结果的占位，`merge` 就只给稳定的。
        self.plan.pieces.push(Piece {
            frames: [cut, cut],
            cut: [Some(cut), None],
            speech: vec![],
        });
        let merged = merge(&self.plan, &self.done, self.precision).segments;
        self.plan.pieces.pop();
        self.number(merged)
    }

    /// 后面不会再有相接的片了：剩下的全放出来。
    pub fn flush(&mut self) -> Vec<Segment> {
        let merged = merge(&self.plan, &self.done, self.precision).segments;
        let new = self.number(merged);
        self.plan.pieces.clear();
        self.done.clear();
        self.given = 0;
        new
    }

    /// 最后一段定稿以后的文字：还没放出来的，接上几片还没定的。
    pub fn preview(&self, drafts: Vec<(Piece, Raw)>) -> (u64, String) {
        let mut plan = self.plan.clone();
        let mut done = self.done.clone();
        for (piece, raw) in drafts {
            plan.pieces.push(piece);
            done.push(raw);
        }
        let merged = merge(&plan, &done, self.precision).segments;
        let rest = merged.get(self.given..).unwrap_or_default();
        let mut text = String::new();
        for segment in rest {
            let next = segment.text.trim();
            // 中文之间不加空格。
            let wide = |c: Option<char>| c.is_none_or(|c| c as u32 >= 0x2e80);
            if !wide(text.chars().last()) && !wide(next.chars().next()) {
                text.push(' ');
            }
            text.push_str(next);
        }
        (rest.first().map_or(0, |s| s.start_ms), text)
    }

    fn number(&mut self, merged: Vec<Segment>) -> Vec<Segment> {
        let mut new: Vec<_> = merged.into_iter().skip(self.given).collect();
        self.given += new.len();
        for segment in &mut new {
            self.count += 1;
            segment.n = self.count;
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        backend::Utterance,
        stream::split::{
            Limits,
            tests::{Random, split},
        },
        time::FRAMES_PER_MS,
        transcript::Word,
    };

    /// 每 300 毫秒一个词；认同一处的两片，时间差几十毫秒，偶尔认得不一样。
    fn recognize(piece: &Piece, random: &mut Random, precision: Precision) -> Raw {
        let [start, end] = piece.frames.map(|f| f / FRAMES_PER_MS);
        let words: Vec<_> = (start.div_ceil(300)..end / 300)
            .map(|i| {
                let text = match (random.below(20), i % 11) {
                    (0, _) => "嗯".into(),
                    (_, 10) => "。".into(),
                    (_, 5) => format!("word{i} "),
                    _ => char::from_u32(0x4e00 + (i * 37 % 5000) as u32)
                        .unwrap()
                        .to_string(),
                };
                Word {
                    start_ms: i * 300 - start + random.below(60),
                    end_ms: None,
                    text,
                }
            })
            .collect();
        let text = words.iter().map(|w| w.text.as_str()).collect();
        Raw {
            utterances: vec![Utterance {
                start_ms: 0,
                end_ms: end - start,
                speaker: None,
                text,
                words: if precision == Precision::Sentence {
                    words
                } else {
                    vec![]
                },
            }],
            ..Raw::default()
        }
    }

    #[test]
    fn streaming_equals_one_merge() {
        let mut forced = 0;
        for seed in 0..30 {
            for precision in [Precision::Sentence, Precision::Segment] {
                let mut random = Random(seed);
                let pcm = random.talk(200);
                let mut assembler = Assembler::new(precision, 5000);
                let mut plan = assembler.plan.clone();
                let (mut done, mut streamed) = (vec![], vec![]);
                for slice in split(Limits::DEFAULT, &pcm, 1600) {
                    forced += usize::from(slice.piece.cut[1].is_some());
                    let raw = if random.below(15) == 0 {
                        Raw::default()
                    } else {
                        recognize(&slice.piece, &mut random, precision)
                    };
                    plan.pieces.push(slice.piece.clone());
                    done.push(raw.clone());
                    streamed.extend(assembler.add(slice.piece, raw));
                }
                streamed.extend(assembler.flush());
                assert_eq!(streamed, merge(&plan, &done, precision).segments, "{seed}");
            }
        }
        assert!(forced > 40, "{forced}");
    }

    #[test]
    fn preview_continues_after_the_last_final() {
        let mut random = Random(1);
        let precision = Precision::Sentence;
        let second = |s: u64| s * 1000 * FRAMES_PER_MS;
        let piece = |a, b, cut| Piece {
            frames: [second(a), second(b)],
            cut,
            speech: vec![[second(a), second(b)]],
        };
        let cut = Some(second(20));
        let mut assembler = Assembler::new(precision, 0);
        let first = Piece {
            frames: [0, second(20) + 8000],
            ..piece(0, 20, [None, cut])
        };
        let raw = recognize(&first, &mut random, precision);
        let given = assembler.add(first, raw);
        let next = Piece {
            frames: [second(20) - 8000, second(25)],
            ..piece(20, 25, [cut, None])
        };
        let raw = recognize(&next, &mut random, precision);
        let (start, text) = assembler.preview(vec![(next.clone(), raw.clone())]);
        let rest = assembler.add(next, raw);
        assert!(!given.is_empty() && !rest.is_empty());
        assert_eq!(start, rest[0].start_ms);
        let squeeze = |s: String| s.replace(' ', "");
        assert_eq!(
            squeeze(text),
            squeeze(rest.into_iter().map(|s| s.text).collect())
        );
        assert_eq!(assembler.preview(vec![]).1, "");
    }
}
