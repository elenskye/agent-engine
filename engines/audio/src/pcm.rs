//! 一条连续的 16 kHz 单声道 PCM：解码层交出来的样子，上层（语音检测、切片、转写）只认它。
//!
//! 只能顺着读：接着做、裁后面一段都从头解过去再丢掉。一小时的录音解一遍只要几秒，换来取到的 PCM
//! 和从头解的一帧不差，不用管各种编码的预卷。

use engine_core::Cancel;

use crate::{Error, time::Frame, time::Origin};

pub trait Pcm {
    /// 第 0 帧在原时间线上的位置。
    fn origin(&self) -> Origin;

    /// 接着读，填进 `out` 的开头，交回读了几帧；0 是读完了。没读完时至少交一帧，不一定填满。
    fn read(&mut self, out: &mut [i16]) -> Result<usize, Error>;

    /// 丢掉接下来的 `frames` 帧；不够就到结尾，交回真丢了几帧。
    fn skip(&mut self, frames: Frame, cancel: &Cancel) -> Result<Frame, Error> {
        let mut scratch = vec![0; 16_384];
        let mut left = frames;
        while left > 0 {
            cancel.check()?;
            let want = left.min(scratch.len() as Frame) as usize;
            match self.read(&mut scratch[..want])? {
                0 => break,
                n => left -= n as Frame,
            }
        }
        Ok(frames - left)
    }
}

/// 放在内存里的 PCM：测试，和调用方自己有 PCM 的时候用。
pub struct Memory<'a> {
    samples: &'a [i16],
    at: usize,
    origin: Origin,
}

impl<'a> Memory<'a> {
    pub fn new(samples: &'a [i16], origin: Origin) -> Self {
        Self {
            samples,
            at: 0,
            origin,
        }
    }
}

impl Pcm for Memory<'_> {
    fn origin(&self) -> Origin {
        self.origin
    }

    fn read(&mut self, out: &mut [i16]) -> Result<usize, Error> {
        let n = out.len().min(self.samples.len() - self.at);
        out[..n].copy_from_slice(&self.samples[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipping_stops_at_the_end() {
        let samples: Vec<i16> = (0..100).collect();
        let mut pcm = Memory::new(&samples, Origin::ZERO);
        assert_eq!(pcm.skip(40, &Cancel::new()).unwrap(), 40);
        let mut out = [0; 3];
        assert_eq!(pcm.read(&mut out).unwrap(), 3);
        assert_eq!(out, [40, 41, 42]);
        assert_eq!(pcm.skip(1000, &Cancel::new()).unwrap(), 57);
        assert_eq!(pcm.read(&mut out).unwrap(), 0);
    }
}
