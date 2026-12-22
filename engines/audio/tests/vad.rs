#![cfg(feature = "decode")]

use engine_audio::{
    Cancel, Error,
    pcm::{Memory, Pcm},
    time::Origin,
    vad::{scan, scan_until},
};

#[test]
fn scan_counts_partial_frames_and_preserves_detector_state() {
    let samples: Vec<i16> = (0..769).map(|i| (i * 137 % 10000) as i16).collect();
    let mut pcm = Memory::new(&samples, Origin::ZERO);
    let mut progress = Vec::new();
    let activity = scan(&mut pcm, 769, &Cancel::new(), &mut |n| progress.push(n)).unwrap();
    assert_eq!(activity.hop, 256);
    assert_eq!(activity.frames, 769);
    assert_eq!(activity.voice.len(), 4);
    assert_eq!(progress.last(), Some(&769));
    let mut detector = earshot::Detector::default();
    for (chunk, score) in samples.chunks(256).zip(activity.voice) {
        let mut data = [0; 256];
        data[..chunk.len()].copy_from_slice(chunk);
        assert_eq!(score, detector.predict(data.as_slice()).as_f32());
    }
}

#[test]
fn short_reads_limit_and_cancel() {
    struct Short<'a>(Memory<'a>);
    impl Pcm for Short<'_> {
        fn origin(&self) -> Origin {
            self.0.origin()
        }
        fn read(&mut self, out: &mut [i16]) -> Result<usize, Error> {
            let n = out.len().min(17);
            self.0.read(&mut out[..n])
        }
    }
    let samples = [0; 513];
    let mut short = Short(Memory::new(&samples, Origin::ZERO));
    let activity = scan(&mut short, 513, &Cancel::new(), &mut |_| {}).unwrap();
    assert_eq!(activity.frames, 513);
    assert_eq!(activity.voice.len(), 3);
    assert!(matches!(
        scan(
            &mut Memory::new(&samples, Origin::ZERO),
            512,
            &Cancel::new(),
            &mut |_| {}
        ),
        Err(Error::TooLarge(_))
    ));
    let cancel = Cancel::new();
    assert_eq!(
        scan(
            &mut Memory::new(&samples, Origin::ZERO),
            513,
            &cancel,
            &mut |_| cancel.cancel()
        ),
        Err(Error::Cancelled)
    );
    assert_eq!(
        scan_until(
            &mut Memory::new(&samples, Origin::ZERO),
            513,
            &Cancel::new(),
            &mut |_| Err(Error::Timeout("测试时限".into()))
        ),
        Err(Error::Timeout("测试时限".into()))
    );
}
