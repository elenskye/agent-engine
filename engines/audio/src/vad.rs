//! 顺着 PCM 跑一次 Earshot，概率格子与原采样帧一一对应。

use crate::{Cancel, Error, pcm::Pcm, plan::Activity, time::Frame};

pub const NAME: &str = "earshot-2.0";

pub fn scan(
    pcm: &mut dyn Pcm,
    max: Frame,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Frame),
) -> Result<Activity, Error> {
    scan_until(pcm, max, cancel, &mut |n| {
        progress(n);
        Ok(())
    })
}

/// 调用方可在进度检查点结束检测（如到达调用时限）。
pub fn scan_until(
    pcm: &mut dyn Pcm,
    max: Frame,
    cancel: &Cancel,
    progress: &mut dyn FnMut(Frame) -> Result<(), Error>,
) -> Result<Activity, Error> {
    let mut detector = earshot::Detector::default();
    let mut activity = Activity {
        hop: earshot::FRAME_SIZE as u32,
        voice: Vec::new(),
        frames: 0,
    };
    // Detector 自己初始化上下文，首格也有分数；整条音轨不重置状态。
    loop {
        let mut data = [0; earshot::FRAME_SIZE];
        let mut filled = 0;
        while filled < data.len() {
            cancel.check()?;
            let n = pcm.read(&mut data[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
            activity.frames += n as Frame;
            if activity.frames > max {
                return Err(Error::TooLarge("音轨帧数过多".into()));
            }
        }
        if filled == 0 {
            break;
        }
        activity
            .voice
            .push(detector.predict(data.as_slice()).as_f32());
        progress(activity.frames)?;
        cancel.check()?;
        if filled < data.len() {
            break;
        }
    }
    Ok(activity)
}
