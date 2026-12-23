//! 边收边切：语音检测一路留着，静音够久或一片太长就交出一片。片的约定和 `plan` 的一样。

use crate::{
    plan::{Activity, Params, Piece, quiet_cut},
    time::{FRAMES_PER_MS, Frame},
};

const HOP: usize = earshot::FRAME_SIZE;

/// 一格音频 → 有声概率。
type Voice = dyn FnMut(&[i16]) -> f32;

/// 什么时候收一片；都是毫秒，静音按没垫边的算。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// 静音这么久、话也够多了就收。
    pub pause: u64,
    pub pause_speech: u64,
    /// 静音这么久，话再短也收。
    pub long_pause: u64,
    /// 片已经这么长了，小停顿也收。不能短于 `Params::min_silence_ms`。
    pub full: u64,
    pub full_pause: u64,
    /// 到这么长强切。
    pub max: u64,
    /// 强切时切点两侧各留多少重叠。
    pub overlap: u64,
}

impl Limits {
    /// 拿两场会议比过：`pause_speech` 用 3 秒，中文多错半个百分点，出字只早不到一秒。
    pub const DEFAULT: Self = Self {
        pause: 600,
        pause_speech: 5000,
        long_pause: 1500,
        full: 15_000,
        full_pause: 240,
        max: 28_000,
        overlap: 500,
    };
}

/// 收好的一片和它的音频。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slice {
    pub piece: Piece,
    /// `piece.speech` 各段没垫边的样子。
    pub spoken: Vec<[Frame; 2]>,
    pub pcm: Vec<i16>,
}

/// 一段连着的声音；`end` 是 `None` 时还在响。
#[derive(Clone, Copy)]
struct Region {
    start: Frame,
    end: Option<Frame>,
}

pub(crate) struct Splitter {
    limits: Limits,
    params: Params,
    voice: Box<Voice>,
    /// 推进来还没检测的。
    queue: Vec<i16>,
    /// 检测过、还用得着的音频和概率，都从 `base` 起；`base` 总在格子边上。
    audio: Vec<i16>,
    activity: Activity,
    base: Frame,
    now: Frame,
    /// 前一片的终点，垫边不越过它。
    floor: Frame,
    /// 开着的这片：左边的强切点、起点、已经定了的语音段（没垫边）。
    left: Option<Frame>,
    start: Option<Frame>,
    speech: Vec<[Frame; 2]>,
    /// 最近一段声音：还在响，或停了还不到最短静音。
    region: Option<Region>,
}

impl Splitter {
    pub fn new(limits: Limits) -> Self {
        Self::with(limits, detector())
    }

    fn with(limits: Limits, voice: Box<Voice>) -> Self {
        Self {
            limits,
            params: Params::DEFAULT,
            voice,
            queue: vec![],
            audio: vec![],
            activity: Activity {
                hop: HOP as u32,
                voice: vec![],
                frames: 0,
            },
            base: 0,
            now: 0,
            floor: 0,
            left: None,
            start: None,
            speech: vec![],
            region: None,
        }
    }

    pub fn push(&mut self, pcm: &[i16]) {
        self.queue.extend_from_slice(pcm);
    }

    /// 能检测、还没检测的有几帧；不满一格的零头要等后面的音频，不算积着。
    pub fn queued(&self) -> usize {
        self.queue.len() / HOP * HOP
    }

    /// 接着检测，直到收好一片或音频不够一格。
    pub fn next(&mut self) -> Option<Slice> {
        let queue = std::mem::take(&mut self.queue);
        let mut used = 0;
        let mut slice = None;
        while slice.is_none() && queue.len() - used >= HOP {
            slice = self.hop(&queue[used..used + HOP]);
            used += HOP;
        }
        self.queue = queue;
        self.queue.drain(..used);
        slice
    }

    /// 不再有音频了：一片片交完剩下的。
    pub fn finish(&mut self) -> Option<Slice> {
        if let Some(slice) = self.next() {
            return Some(slice);
        }
        if !self.queue.is_empty() {
            let rest = std::mem::take(&mut self.queue);
            if let Some(slice) = self.hop(&rest) {
                return Some(slice);
            }
        }
        if let Some(region) = self.region.take() {
            self.settle(region.start, region.end.unwrap_or(self.now));
        }
        self.start.map(|start| {
            let last = self.speech.last().map_or(start, |s| s[1]);
            self.close(start, (last + self.pad()).min(self.now))
        })
    }

    /// 开着的这片：起点，和到哪为止的音频一定归它（以后怎么切都不会变少）。
    pub fn open(&self) -> Option<[Frame; 2]> {
        let start = self.start?;
        let tail = self.tail(start);
        let ready = if tail == self.now {
            tail
        } else {
            tail + self.pad().min((self.now - tail) / 2)
        };
        let [earliest, _] = self.cut_window(start);
        let half = self.half();
        if self.now < earliest + half {
            return Some([start, ready]);
        }
        // 以后强切只会切在现在最静的地方，或者更后面。
        let hop = HOP as Frame;
        let cut = (self.quietest(earliest, self.now - half) / hop * hop).max(earliest);
        Some([start, ready.min(cut + half)])
    }

    /// 开着的这片到现在为止，给临时文字用：片、音频和话说到哪。
    pub fn draft(&self) -> Option<(Piece, &[i16], Frame)> {
        let start = self.start?;
        let tail = self.tail(start);
        let end = (tail + self.pad()).min(self.now);
        let piece = Piece {
            frames: [start, end],
            cut: [self.left, None],
            speech: vec![[start, end]],
        };
        Some((piece, self.audio(start, end), tail))
    }

    /// 检测过、还留着的一段音频。
    pub fn audio(&self, from: Frame, to: Frame) -> &[i16] {
        &self.audio[(from - self.base) as usize..(to - self.base) as usize]
    }

    fn pad(&self) -> Frame {
        Frame::from(self.params.pad_ms) * FRAMES_PER_MS
    }

    fn half(&self) -> Frame {
        self.limits.overlap * FRAMES_PER_MS
    }

    /// 话说到哪了：太短、还不算数的声音不算。
    fn tail(&self, start: Frame) -> Frame {
        let last = self.speech.last().map_or(start, |s| s[1]);
        match self.region {
            Some(r) if self.long_enough(r.start, r.end.unwrap_or(self.now)) => {
                r.end.unwrap_or(self.now)
            }
            _ => last,
        }
    }

    fn long_enough(&self, start: Frame, end: Frame) -> bool {
        end - start >= Frame::from(self.params.min_speech_ms) * FRAMES_PER_MS
    }

    fn settle(&mut self, start: Frame, end: Frame) {
        if self.long_enough(start, end) {
            self.begin(start);
            self.speech.push([start, end]);
        }
    }

    fn begin(&mut self, speech: Frame) {
        let start = speech.saturating_sub(self.pad()).max(self.floor);
        self.start.get_or_insert(start);
    }

    fn hop(&mut self, pcm: &[i16]) -> Option<Slice> {
        // 只有最后一格会不满，补零再检测。
        let mut block = [0; HOP];
        block[..pcm.len()].copy_from_slice(pcm);
        let p = (self.voice)(&block);
        let at = self.now;
        self.now += pcm.len() as Frame;
        self.audio.extend_from_slice(pcm);
        self.activity.voice.push(p);
        self.activity.frames += pcm.len() as Frame;

        match &mut self.region {
            Some(r) if r.end.is_none() => {
                if p < self.params.off {
                    r.end = Some(at);
                }
            }
            Some(r) => {
                if p >= self.params.on {
                    r.end = None;
                }
            }
            None => {
                if p >= self.params.on {
                    self.region = Some(Region {
                        start: at,
                        end: None,
                    });
                }
            }
        }
        if let Some(r) = self.region {
            let silence = Frame::from(self.params.min_silence_ms) * FRAMES_PER_MS;
            match r.end {
                Some(end) if self.now - end >= silence => {
                    self.region = None;
                    self.settle(r.start, end);
                }
                end if self.long_enough(r.start, end.unwrap_or(self.now)) => self.begin(r.start),
                _ => {}
            }
        }
        let slice = self.start.and_then(|start| self.cut(start));
        self.trim();
        slice
    }

    fn cut(&mut self, start: Frame) -> Option<Slice> {
        let ms = |ms: u64| ms * FRAMES_PER_MS;
        let length = self.now - start;
        if length >= ms(self.limits.max) {
            return Some(self.force(start));
        }
        if self.region.is_some() {
            return None;
        }
        let last = self.speech.last().map_or(start, |s| s[1]);
        let silence = self.now - last;
        let spoken: Frame = self.speech.iter().map(|s| s[1] - s[0]).sum();
        let limits = self.limits;
        (silence >= ms(limits.long_pause)
            || silence >= ms(limits.pause) && spoken >= ms(limits.pause_speech)
            || silence >= ms(limits.full_pause) && length >= ms(limits.full))
        // 右边垫到静音的一半为止，另一半留给下一片垫左边。
        .then(|| self.close(start, last + self.pad().min(silence / 2)))
    }

    /// 在静音处收片，不留重叠。
    fn close(&mut self, start: Frame, end: Frame) -> Slice {
        let slice = Slice {
            piece: Piece {
                frames: [start, end],
                cut: [self.left, None],
                speech: self.padded(&self.speech, start, end),
            },
            spoken: self.speech.clone(),
            pcm: self.audio(start, end).to_vec(),
        };
        self.floor = end;
        self.left = None;
        self.start = None;
        self.speech.clear();
        slice
    }

    /// 切点最早、最晚在哪，和 `plan::build` 一样。
    fn cut_window(&self, start: Frame) -> [Frame; 2] {
        let max = self.limits.max * FRAMES_PER_MS;
        let half = self.half();
        let latest = start + max - half;
        [(start + max / 2).max(start + half + 1).min(latest), latest]
    }

    fn quietest(&self, earliest: Frame, latest: Frame) -> Frame {
        self.base + quiet_cut(&self.activity, earliest - self.base, latest - self.base)
    }

    fn force(&mut self, start: Frame) -> Slice {
        let [earliest, latest] = self.cut_window(start);
        let half = self.half();
        let cut = self.quietest(earliest, latest);
        let end = cut + half;
        let next = cut - half;
        let mut all = self.speech.clone();
        if let Some(r) = self.region {
            all.push([r.start, r.end.unwrap_or(self.now)]);
        }
        all.retain(|s| s[0] < end);
        let last = all.last().map_or(start, |s| s[1]);
        let slice = Slice {
            piece: Piece {
                frames: [start, end],
                cut: [self.left, Some(cut)],
                speech: self.padded(&all, start, (last + self.pad()).min(end)),
            },
            spoken: all.iter().map(|s| [s[0], s[1].min(end)]).collect(),
            pcm: self.audio(start, end).to_vec(),
        };
        self.left = Some(cut);
        self.start = Some(next);
        self.speech.retain(|s| s[1] > next);
        if let Some(first) = self.speech.first_mut() {
            first[0] = first[0].max(next);
        }
        if let Some(r) = &mut self.region {
            r.start = r.start.max(next);
        }
        slice
    }

    /// 两头垫边；第一段从 `start` 起、最后一段到 `end`，中间的不重叠。
    fn padded(&self, speech: &[[Frame; 2]], start: Frame, end: Frame) -> Vec<[Frame; 2]> {
        let pad = self.pad();
        let mut out: Vec<[Frame; 2]> = Vec::with_capacity(speech.len());
        for (i, s) in speech.iter().enumerate() {
            let from = out
                .last()
                .map_or(start, |p| s[0].saturating_sub(pad).max(p[1]));
            let to = speech
                .get(i + 1)
                .map_or(end, |next| s[1] + pad.min((next[0] - s[1]) / 2));
            out.push([from, to]);
        }
        out
    }

    fn trim(&mut self) {
        let speech = self.region.map_or(self.now, |r| r.start);
        let keep = self
            .start
            .unwrap_or_else(|| speech.saturating_sub(self.pad()).max(self.floor));
        let hops = (keep - self.base) as usize / HOP;
        self.audio.drain(..hops * HOP);
        self.activity.voice.drain(..hops);
        self.base += (hops * HOP) as Frame;
    }
}

#[cfg(not(test))]
fn detector() -> Box<Voice> {
    let mut detector = earshot::Detector::default();
    Box::new(move |pcm| detector.predict(pcm).as_f32())
}

/// 单元测试里样本值就是概率（千分之几）；真的检测由 `tests/stream.rs` 盖住。
#[cfg(test)]
fn detector() -> Box<Voice> {
    Box::new(|pcm| f32::from(pcm[0]) / 1000.0)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{plan, time::Origin};

    pub const TALK: i16 = 1000;

    /// 几段（毫秒，样本值）接成一条音频。
    pub fn signal(parts: &[(u64, i16)]) -> Vec<i16> {
        parts
            .iter()
            .flat_map(|&(ms, v)| vec![v; (ms * FRAMES_PER_MS) as usize])
            .collect()
    }

    pub struct Random(pub u64);
    impl Random {
        pub fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) % n
        }
        /// 长短不一的说话和停顿；概率也随机，几个门槛两边都有。
        pub fn talk(&mut self, seconds: u64) -> Vec<i16> {
            let mut pcm = vec![];
            while (pcm.len() as u64) < seconds * 1000 * FRAMES_PER_MS {
                let loud = self.below(3) > 0;
                let hops = self.below(if loud { 700 } else { 60 }) + 1;
                for _ in 0..hops {
                    let v = if loud {
                        200 + self.below(800)
                    } else {
                        self.below(300)
                    };
                    pcm.extend([v as i16; HOP]);
                }
            }
            pcm
        }
    }

    pub fn split(limits: Limits, pcm: &[i16], block: usize) -> Vec<Slice> {
        let mut splitter = Splitter::new(limits);
        let mut out = vec![];
        for block in pcm.chunks(block) {
            splitter.push(block);
            while let Some(slice) = splitter.next() {
                out.push(slice);
            }
        }
        while let Some(slice) = splitter.finish() {
            out.push(slice);
        }
        out
    }

    const NEVER: Limits = Limits {
        pause: 1 << 40,
        long_pause: 1 << 40,
        full: 1 << 40,
        max: 1 << 40,
        ..Limits::DEFAULT
    };

    #[test]
    fn speech_matches_the_file_plan() {
        for seed in 0..200 {
            let mut pcm = Random(seed).talk(20);
            pcm.truncate(pcm.len() - seed as usize);
            let activity = Activity {
                hop: HOP as u32,
                voice: pcm.chunks(HOP).map(|c| f32::from(c[0]) / 1000.0).collect(),
                frames: pcm.len() as Frame,
            };
            let whole = plan::build(
                &activity,
                "x",
                Origin::ZERO,
                [0, activity.frames],
                None,
                &Params::DEFAULT,
            );
            let speech = |pieces: Vec<Piece>| pieces.into_iter().flat_map(|p| p.speech).collect();
            let expected: Vec<_> = speech(whole.pieces);
            let actual: Vec<_> = speech(
                split(NEVER, &pcm, 1000)
                    .into_iter()
                    .map(|s| s.piece)
                    .collect(),
            );
            assert_eq!(actual, expected, "{seed}");
        }
    }

    #[test]
    fn pieces_do_not_depend_on_push_sizes_and_never_overlap() {
        for seed in 0..30 {
            let pcm = Random(seed).talk(120);
            let slices = split(Limits::DEFAULT, &pcm, 1600);
            assert_eq!(slices, split(Limits::DEFAULT, &pcm, 77_777), "{seed}");
            for s in &slices {
                let [start, end] = s.piece.frames;
                assert!(end - start <= 28_000 * FRAMES_PER_MS);
                assert_eq!(s.pcm, pcm[start as usize..end as usize]);
                assert_eq!(s.piece.speech[0][0], start);
                assert!(s.piece.speech.last().unwrap()[1] <= end);
            }
            for w in slices.windows(2) {
                let [a, b] = [&w[0].piece, &w[1].piece];
                assert_eq!(a.cut[1], b.cut[0]);
                match a.cut[1] {
                    Some(cut) => assert_eq!([a.frames[1] - 8000, b.frames[0] + 8000], [cut; 2]),
                    None => assert!(a.frames[1] <= b.frames[0]),
                }
            }
        }
    }

    /// 边说边发的音频，收片时不能发现多发了。
    #[test]
    fn open_audio_always_belongs_to_the_piece() {
        for seed in 0..15 {
            let pcm = Random(seed).talk(120);
            let mut splitter = Splitter::new(Limits::DEFAULT);
            let mut sent: Option<[Frame; 2]> = None;
            for block in pcm.chunks(HOP) {
                splitter.push(block);
                if let Some(slice) = splitter.next()
                    && let Some(sent) = sent.take()
                {
                    assert_eq!(slice.piece.frames[0], sent[0]);
                    assert!(slice.piece.frames[1] >= sent[1], "{seed}");
                }
                if let Some(open) = splitter.open() {
                    let before = sent.unwrap_or(open);
                    assert!(open[0] == before[0] && open[1] >= before[1], "{seed}");
                    sent = Some(open);
                }
            }
        }
    }

    #[test]
    fn both_pauses_cut_exactly_at_the_threshold() {
        // 说多久、停多久（一格 16 毫秒）、收不收
        for (talk, pause, cut) in [
            (5008, 592, false),
            (5008, 608, true),
            (4992, 608, false),
            (512, 1488, false),
            (512, 1504, true),
            (15_008, 224, false),
            (15_008, 240, true),
        ] {
            let lead = 640;
            let mut splitter = Splitter::new(Limits::DEFAULT);
            splitter.push(&signal(&[(lead, 0), (talk, TALK), (pause, 0)]));
            let slice = splitter.next();
            assert_eq!(slice.is_some(), cut, "{talk} {pause}");
            if let Some(slice) = slice {
                let end = lead + talk + (pause / 2).min(320);
                assert_eq!(
                    slice.piece.frames,
                    [lead - 320, end].map(|ms| ms * FRAMES_PER_MS)
                );
                // 马上又开口：左边的垫边不越过前一片。
                splitter.push(&signal(&[(1008, TALK)]));
                assert_eq!(splitter.next(), None);
                let next = splitter.finish().unwrap().piece.frames[0];
                let speech = lead + talk + pause;
                assert_eq!(next, end.max(speech - 320) * FRAMES_PER_MS);
            }
        }
    }

    #[test]
    fn long_talk_is_cut_at_the_quietest_spot_with_overlap() {
        let mut pcm = signal(&[(20_000, TALK), (48, 400), (20_000, TALK)]);
        let slices = split(Limits::DEFAULT, &pcm, 1600);
        assert_eq!(slices.len(), 2);
        let cut = slices[0].piece.cut[1].unwrap();
        assert!((20_000..=20_048).contains(&(cut / FRAMES_PER_MS)));
        assert_eq!(slices[1].piece.cut, [Some(cut), None]);
        assert_eq!(slices[1].piece.frames[1], pcm.len() as Frame);
        // 咳一声不算话，也不会把前一片拖住。
        pcm = signal(&[(4000, TALK), (320, 0), (96, TALK), (192, 0)]);
        assert_eq!(split(Limits::DEFAULT, &pcm, 1600).len(), 1);
        assert!(split(Limits::DEFAULT, &signal(&[(500, 0), (96, TALK)]), 1600).is_empty());
    }
}
