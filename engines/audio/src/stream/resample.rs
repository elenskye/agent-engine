//! 16 kHz → 24 kHz（升 3 降 2）的多相 FIR。跨块连续：同样的音频怎么切块推，出来的都逐位相同。

/// 每一相的抽头数；一共 `3 * SPAN` 个，过渡带约 1 kHz：7 kHz 以下平，8 kHz 以上（全部镜像）压 60 dB 以上。
const SPAN: usize = 71;
const TAPS: usize = 3 * SPAN;
/// 滤波器的延迟，按 48 kHz 算；输出时扣掉，和输入对齐。
const DELAY: u64 = (TAPS as u64 - 1) / 2;

pub(super) struct Resampler {
    taps: Vec<f32>,
    /// 还会用到的输入，第一个是全部输入里的第 `first` 个。
    input: Vec<i16>,
    first: u64,
    /// 下一个要出的样本。
    next: u64,
}

impl Resampler {
    pub fn new() -> Self {
        Self {
            taps: taps(),
            input: Vec::new(),
            first: 0,
            next: 0,
        }
    }

    pub fn push(&mut self, pcm: &[i16]) -> Vec<i16> {
        self.input.extend_from_slice(pcm);
        let len = self.first + self.input.len() as u64;
        // 第 n 个输出要用到第 (2n + DELAY) / 3 个输入为止
        let out = self.run(|n| (2 * n + DELAY) / 3 < len);
        let keep = self.oldest(self.next).min(len) - self.first;
        self.input.drain(..keep as usize);
        self.first += keep;
        out
    }

    /// 冲出尾巴并复位，后面的音频从头算起。一片一共出 `ceil(输入 × 1.5)` 个。
    pub fn finish(&mut self) -> Vec<i16> {
        let len = self.first + self.input.len() as u64;
        let out = self.run(|n| 2 * n < 3 * len);
        self.input.clear();
        self.first = 0;
        self.next = 0;
        out
    }

    /// 第 `n` 个输出用到的最早一个输入。
    fn oldest(&self, n: u64) -> u64 {
        (2 * n + DELAY).saturating_sub(TAPS as u64 - 1).div_ceil(3)
    }

    fn run(&mut self, more: impl Fn(u64) -> bool) -> Vec<i16> {
        let mut out = Vec::new();
        while more(self.next) {
            let at = 2 * self.next + DELAY;
            let from = self.oldest(self.next);
            let sum: f32 = (from..=at / 3)
                .map_while(|i| Some((i, *self.input.get((i - self.first) as usize)?)))
                .map(|(i, x)| f32::from(x) * self.taps[(at - 3 * i) as usize])
                .sum();
            // `as` 自己夹到 i16 的范围
            out.push(sum.round() as i16);
            self.next += 1;
        }
        out
    }
}

/// Kaiser 窗的低通，截在 7.5 kHz（按 48 kHz 算），增益 3 补回插零。
fn taps() -> Vec<f32> {
    const BETA: f64 = 6.8;
    let cut = 7_500.0 / 48_000.0;
    let half = DELAY as f64;
    let raw: Vec<f64> = (0..TAPS)
        .map(|i| {
            let x = i as f64 - half;
            let sinc = if x == 0.0 {
                2.0 * cut
            } else {
                (2.0 * std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * x)
            };
            sinc * bessel(BETA * (1.0 - (x / half).powi(2)).max(0.0).sqrt())
        })
        .collect();
    let gain = 3.0 / raw.iter().sum::<f64>();
    raw.iter().map(|t| (t * gain) as f32).collect()
}

/// 第一类零阶修正贝塞尔函数。
fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn whole(pcm: &[i16]) -> Vec<i16> {
        let mut r = Resampler::new();
        let mut out = r.push(pcm);
        out.extend(r.finish());
        out
    }

    fn wave(rate: f64, n: usize, phase: impl Fn(f64) -> f64) -> Vec<f64> {
        (0..n)
            .map(|i| 12_000.0 * phase(i as f64 / rate).sin())
            .collect()
    }

    /// 和理想输出比，误差低于信号多少 dB；两头各去掉 10 毫秒。
    fn error_db(phase: impl Fn(f64) -> f64 + Copy) -> f64 {
        let input: Vec<i16> = wave(16_000.0, 16_000, phase)
            .iter()
            .map(|x| x.round() as i16)
            .collect();
        let got = whole(&input);
        let want = wave(24_000.0, 24_000, phase);
        assert_eq!(got.len(), want.len());
        let (mut signal, mut error) = (0.0, 0.0);
        for (g, w) in got.iter().zip(&want).skip(240).take(24_000 - 480) {
            signal += w * w;
            error += (f64::from(*g) - w).powi(2);
        }
        10.0 * (error / signal).log10()
    }

    #[test]
    fn passband_is_flat_and_images_stay_below_60_db() {
        for hz in [50.0, 440.0, 1_000.0, 3_000.0, 5_000.0, 6_000.0, 7_000.0] {
            let db = error_db(|t| 2.0 * PI * hz * t);
            assert!(db < -60.0, "{hz} Hz：{db:.1} dB");
        }
        // 一秒从 50 Hz 扫到 7 kHz
        let db = error_db(|t| 2.0 * PI * (50.0 * t + (7_000.0 - 50.0) / 2.0 * t * t));
        assert!(db < -60.0, "扫频：{db:.1} dB");
        // 8 kHz 以上整段是镜像区
        let taps = taps();
        for hz in (8_000..=24_000).step_by(20) {
            let w = 2.0 * PI * f64::from(hz) / 48_000.0;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, t) in taps.iter().enumerate() {
                re += f64::from(*t) * (w * i as f64).cos();
                im += f64::from(*t) * (w * i as f64).sin();
            }
            let db = 20.0 * ((re * re + im * im).sqrt() / 3.0).log10();
            assert!(db < -60.0, "{hz} Hz：{db:.1} dB");
        }
    }

    #[test]
    fn chunking_never_changes_a_bit_and_finish_resets() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 16
        };
        let pcm: Vec<i16> = (0..9_001).map(|_| next() as u16 as i16).collect();
        let want = whole(&pcm);
        assert_eq!(want.len(), pcm.len().div_ceil(2) * 3 - 1);
        let mut r = Resampler::new();
        for _ in 0..20 {
            let mut got = Vec::new();
            let mut rest = &pcm[..];
            while !rest.is_empty() {
                let (now, later) = rest.split_at((next() as usize % 700).min(rest.len()));
                got.extend(r.push(now));
                rest = later;
            }
            got.extend(r.finish());
            assert!(got == want);
        }
        assert!(r.finish().is_empty());
        assert_eq!(whole(&[5]).len(), 2);
    }
}
