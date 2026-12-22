//! 时间：原时间线、16 kHz 的采样帧、毫秒和给人看的写法（`docs/design.md` §2）。

use serde::{Deserialize, Serialize};

/// 引擎里统一的采样率。
pub const RATE: u32 = 16_000;
/// 一毫秒几帧。
pub const FRAMES_PER_MS: u64 = RATE as u64 / 1000;

/// 一条 16 kHz PCM 里的第几帧，从 0 起。
pub type Frame = u64;

/// PCM 第 0 帧在原时间线上的位置：`num / den` 秒。照原文件的时间刻度存，不先取整；可以是负的（剪辑表把音轨提前）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub num: i64,
    pub den: u32,
}

impl Origin {
    pub const ZERO: Self = Self { num: 0, den: 1 };

    /// 第 `frame` 帧在原时间线上是第几毫秒（四舍五入，负的算 0）。只在输出时调。
    pub fn ms(self, frame: Frame) -> u64 {
        let den = i128::from(self.den.max(1));
        let rate = i128::from(RATE);
        // (num / den + frame / rate) × 1000，一次取整
        let top = (i128::from(self.num) * rate + i128::from(frame) * den) * 1000;
        let bottom = den * rate;
        ((top + bottom / 2).div_euclid(bottom)).max(0) as u64
    }

    /// 原时间线上 `ms` 毫秒处是第几帧（四舍五入，早于第 0 帧的算 0）。
    pub fn frame(self, ms: u64) -> Frame {
        let den = i128::from(self.den.max(1));
        let rate = i128::from(RATE);
        let top = i128::from(ms) * rate * den - i128::from(self.num) * rate * 1000;
        let bottom = den * 1000;
        ((top + bottom / 2).div_euclid(bottom)).max(0) as Frame
    }
}

/// `12:30`、`1:02:03`、`750`（秒），都可以带小数秒 → 毫秒。
pub fn parse(text: &str) -> Option<u64> {
    let text = text.trim();
    let (clock, fraction) = text.split_once('.').unwrap_or((text, ""));
    if text.ends_with('.') || fraction.len() > 9 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let parts: Vec<u64> = clock
        .split(':')
        .map(|p| {
            (!p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    let seconds = match parts[..] {
        [s] => s,
        [m, s] if s < 60 => m * 60 + s,
        [h, m, s] if m < 60 && s < 60 => (h * 60 + m) * 60 + s,
        _ => return None,
    };
    let ms = format!("{fraction:0<3}")[..3].parse::<u64>().ok()?;
    Some(seconds * 1000 + ms)
}

/// 给人看的时间：`12:30`，超过一小时 `1:02:03`（往下取整到秒）。
pub fn label(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_converts_both_ways_without_early_rounding() {
        let zero = Origin::ZERO;
        assert_eq!((zero.ms(16_000), zero.frame(1000)), (1000, 16_000));
        // 44.1 kHz 的编码延迟 2112 帧 = 47.89 毫秒
        let late = Origin {
            num: 2112,
            den: 44_100,
        };
        assert_eq!(late.ms(0), 48);
        assert_eq!(late.ms(160), 58);
        assert_eq!(late.frame(0), 0);
        assert_eq!(late.frame(1048), 16_002);
        let early = Origin { num: -1, den: 2 };
        assert_eq!((early.ms(0), early.ms(16_000)), (0, 500));
        assert_eq!(early.frame(0), 8000);
        // 12 小时处不丢精度
        let far = 12 * 3600 * u64::from(RATE);
        assert_eq!(late.ms(far), 12 * 3600 * 1000 + 48);
    }

    #[test]
    fn clock_forms() {
        assert_eq!(parse("12:30"), Some(750_000));
        assert_eq!(parse("1:02:03"), Some(3_723_000));
        assert_eq!(parse("750"), Some(750_000));
        assert_eq!(parse(" 1.5 "), Some(1500));
        assert_eq!(parse("00:01.0405"), Some(1040));
        for bad in [
            "", "-1", "1:60", "1:2:3:4", "1:", ":1", "1.", "1.x", "1e3", "十",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(label(750_999), "12:30");
        assert_eq!(label(3_723_000), "1:02:03");
        assert_eq!(label(0), "00:00");
    }
}
