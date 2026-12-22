use engine_audio::{
    backend::{Raw, Utterance},
    merge::merge,
    plan::{Activity, Params, build},
    time::Origin,
    transcript::{Precision, Word},
};

fn raw(words: &[(u64, &str)]) -> Raw {
    Raw {
        utterances: vec![Utterance {
            end_ms: words.last().map_or(0, |w| w.0 + 500),
            words: words
                .iter()
                .map(|&(start_ms, text)| Word {
                    start_ms,
                    end_ms: None,
                    text: text.into(),
                })
                .collect(),
            text: words.iter().map(|w| w.1).collect(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn cuts_and_origin() {
    let plan = build(
        &Activity {
            hop: 1600,
            voice: vec![1.; 40],
            frames: 64_000,
        },
        "test",
        Origin { num: 1, den: 3 },
        [0, 64_000],
        None,
        &Params::DEFAULT,
    );
    let result = merge(
        &plan,
        &[raw(&[
            (0, "Dr. "),
            (100, "Lee "),
            (200, "说"),
            (300, "3.14。"),
            (500, "U.S. "),
            (700, "OK!"),
        ])],
        Precision::Sentence,
    );
    assert_eq!(
        result
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["Dr. Lee 说3.14。", "U.S. OK!"]
    );
    assert_eq!(result.segments[0].start_ms, 333);
    assert_eq!(result.done_ms, 4333);
    for s in &result.segments {
        assert_eq!(
            s.text,
            s.words.iter().map(|w| w.text.as_str()).collect::<String>()
        );
    }
}

#[test]
fn matching_across_cut_never_loses_or_duplicates_word() {
    let plan = build(
        &Activity {
            hop: 1600,
            voice: vec![1.; 60],
            frames: 96_000,
        },
        "test",
        Origin::ZERO,
        [0, 96_000],
        Some(64_000),
        &Params::DEFAULT,
    );
    let left = &plan.pieces[0];
    let right = &plan.pieces[1];
    assert_eq!(plan.pieces.len(), 2);
    let cut = left.cut[1].unwrap() / 16;
    let start = right.frames[0] / 16;
    let results = [
        raw(&[(0, "开头。"), (cut - 300, "你"), (cut + 50, "好")]),
        raw(&[
            (cut - 300 - start, "你"),
            (cut - 50 - start, "好"),
            (cut + 300 - start, "world!"),
        ]),
    ];
    let full = merge(&plan, &results, Precision::Sentence);
    assert_eq!(
        full.segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>(),
        "开头。你好world!"
    );
    let partial = merge(&plan, &results[..1], Precision::Sentence);
    assert_eq!(partial.segments, full.segments[..partial.segments.len()]);
}

#[test]
fn text_seams_speaker_changes_and_long_sentences() {
    let plan = build(
        &Activity {
            hop: 1600,
            voice: vec![1.; 60],
            frames: 96_000,
        },
        "test",
        Origin::ZERO,
        [0, 96_000],
        Some(64_000),
        &Params::DEFAULT,
    );
    for (left, right, expected, seam) in [
        ("他说你好世界", "你好世界再见", "他说你好世界再见", false),
        (
            "We said Hello, WORLD!",
            "hello world again",
            "We said Hello, WORLD!again",
            false,
        ),
        ("对对对", "对对对", "对对对对对对", true),
        ("他说你好", "你好 world", "他说你好你好 world", true),
    ] {
        let results = [left, right].map(|text| Raw {
            utterances: vec![Utterance {
                text: text.into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let all = merge(&plan, &results, Precision::Segment);
        assert_eq!(
            all.segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>(),
            expected
        );
        assert_eq!(all.segments.iter().any(|s| s.seam), seam);
        assert!(
            merge(&plan, &results[..1], Precision::Segment)
                .segments
                .is_empty()
        );
    }
    let plan = build(
        &Activity {
            hop: 1600,
            voice: vec![1.; 500],
            frames: 800_000,
        },
        "test",
        Origin::ZERO,
        [0, 800_000],
        None,
        &Params::DEFAULT,
    );
    let mut first = raw(&[(0, "你好"), (200, "世界。")]).utterances.remove(0);
    first.speaker = Some(9);
    let long: Vec<_> = (0..160)
        .map(|i| (1000 + i * 180 + if i >= 75 { 2000 } else { 0 }, "字"))
        .collect();
    let mut second = raw(&long).utterances.remove(0);
    second.speaker = Some(2);
    let result = merge(
        &plan,
        &[Raw {
            utterances: vec![first, second],
            ..Default::default()
        }],
        Precision::Sentence,
    );
    assert_eq!(result.speakers, 2);
    assert_eq!(result.segments[0].speaker.as_deref(), Some("S1"));
    assert_eq!(result.segments[1].speaker.as_deref(), Some("S2"));
    assert_eq!(result.segments[1].words.len(), 75);
    assert!(
        result
            .segments
            .iter()
            .all(|s| s.text.chars().count() <= 120 && s.end_ms - s.start_ms <= 30_000)
    );
}

#[test]
fn random_stream_roundtrips_and_every_partial_is_a_prefix() {
    let mut state = 43907u64;
    let mut next = |n: u64| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) % n
    };
    for case in 0..80 {
        let mut voice = Vec::new();
        for _ in 0..12 {
            let voiced = next(130) + 10;
            voice.extend((0..voiced).map(|_| 0.51 + next(48) as f32 / 100.));
            let silent = next(45);
            voice.extend((0..silent).map(|_| next(30) as f32 / 100.));
        }
        let frames = voice.len() as u64 * 256 - next(256);
        let activity = Activity {
            hop: 256,
            voice,
            frames,
        };
        let max = 16 * (2500 + next(4500));
        let plan = build(
            &activity,
            "test",
            Origin { num: -7, den: 13 },
            [next(512), frames],
            Some(max),
            &Params::DEFAULT,
        );
        assert!(plan.pieces.iter().all(|p| p.frames[1] - p.frames[0] <= max));
        let repeated = case % 5 == 0;
        let mut stream = Vec::new();
        let mut ms = 0;
        while ms * 16 < frames {
            if plan
                .pieces
                .iter()
                .any(|p| p.frames[0] <= ms * 16 && ms * 16 < p.frames[1])
            {
                let k = stream.len();
                let text = if repeated && k % 7 < 3 {
                    "对".to_string()
                } else if next(8) == 0 {
                    format!("词{k}。")
                } else {
                    format!("word{k} ")
                };
                stream.push((ms, text));
            }
            ms += 140 + next(180);
        }
        let done: Vec<Raw> = plan
            .pieces
            .iter()
            .map(|p| {
                let words: Vec<_> = stream
                    .iter()
                    .filter(|(ms, _)| p.frames[0] <= ms * 16 && ms * 16 < p.frames[1])
                    .map(|(ms, text)| {
                        let time = (i64::try_from(ms * 16 - p.frames[0]).unwrap() / 16
                            + next(121) as i64
                            - 60)
                            .max(0) as u64;
                        (time, text.as_str())
                    })
                    .collect();
                raw(&words)
            })
            .collect();
        let all = merge(&plan, &done, Precision::Sentence);
        let expected = stream
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<String>();
        let actual = all
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>();
        if repeated {
            let mut counts = std::collections::HashMap::new();
            for word in all.segments.iter().flat_map(|s| &s.words) {
                *counts.entry(word.text.as_str()).or_insert(0i32) += 1;
            }
            for (_, text) in &stream {
                let count = counts.entry(text.as_str()).or_insert(0);
                assert!(*count > 0, "case {case}, missing {text}");
                *count -= 1;
            }
        } else {
            assert_eq!(actual, expected, "case {case}");
        }
        for k in 0..=done.len() {
            let partial = merge(&plan, &done[..k], Precision::Sentence);
            assert!(
                all.segments.starts_with(&partial.segments),
                "case {case}, prefix {k}"
            );
            for (i, s) in partial.segments.iter().enumerate() {
                assert_eq!(s.n, i as u32 + 1);
                assert!(s.start_ms <= s.end_ms);
                assert_eq!(
                    s.text,
                    s.words.iter().map(|w| w.text.as_str()).collect::<String>()
                );
                if i > 0 {
                    assert!(
                        partial.segments[i - 1].start_ms <= s.start_ms
                            && partial.segments[i - 1].end_ms <= s.end_ms
                    );
                }
            }
            assert_eq!(
                partial.done_ms,
                plan.origin
                    .ms(plan.pieces.get(k).map_or(plan.range[1], |p| p.frames[0]))
            );
        }
    }
}

#[test]
fn backend_sentence_boundaries_and_speech_cap() {
    let activity = Activity {
        hop: 1600,
        voice: [vec![1.; 20], vec![0.; 20], vec![1.; 20]].concat(),
        frames: 96_000,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, 96_000],
        None,
        &Params {
            pad_ms: 0,
            ..Params::DEFAULT
        },
    );
    let mut first = raw(&[(100, "Hello! "), (300, "你好")]).utterances.remove(0);
    first.end_ms = 3500;
    let mut second = raw(&[(4000, "3"), (4100, "."), (4200, "14。")])
        .utterances
        .remove(0);
    second.start_ms = 4000;
    second.end_ms = 9000;
    let results = [Raw {
        utterances: vec![first, second],
        ..Default::default()
    }];
    let result = merge(&plan, &results, Precision::Sentence);
    assert_eq!(result.segments.len(), 2);
    assert_eq!(result.segments[0].text, "Hello! 你好");
    assert_eq!(result.segments[0].end_ms, 2000);
    assert_eq!(result.segments[1].end_ms, 6000);
}

#[test]
fn contractions_are_one_word_and_repeated_phrases_are_uncertain() {
    let activity = Activity {
        hop: 1600,
        voice: vec![1.; 60],
        frames: 96_000,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, 96_000],
        Some(64_000),
        &Params::DEFAULT,
    );
    for (a, b) in [("I don't", "don't know"), ("是你好你好", "你好你好啊")] {
        let results = [a, b].map(|text| Raw {
            utterances: vec![Utterance {
                text: text.into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let result = merge(&plan, &results, Precision::Segment);
        assert!(result.segments.iter().all(|s| s.seam));
        assert_eq!(
            result
                .segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>(),
            format!("{a}{b}")
        );
    }
}

#[test]
fn a_number_across_a_forced_cut_is_held_back() {
    let activity = Activity {
        hop: 1600,
        voice: vec![0.9; 60],
        frames: 96_000,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, 96_000],
        Some(64_000),
        &Params::DEFAULT,
    );
    let cut = plan.pieces[0].cut[1].unwrap() / 16;
    let next = plan.pieces[1].frames[0] / 16;
    let at = cut - 1500;
    // 后一片才认出小数部分；它落在重叠里，前一片没认出来，或认成了别的。
    for tail in [vec![], vec![(cut - 400, "元")]] {
        let first = [vec![(100, "一共。"), (at, "3.")], tail.clone()].concat();
        let done = [
            raw(&first),
            raw(&[(cut - 400 - next, "14"), (cut + 200 - next, "元。")]),
        ];
        let part = merge(&plan, &done[..1], Precision::Sentence);
        let all = merge(&plan, &done, Precision::Sentence);
        assert_eq!(part.segments.len(), 1, "{:?}", part.segments);
        assert!(all.segments.starts_with(&part.segments), "{all:?}");
    }
}

#[test]
fn people_talking_over_each_other_keep_their_times() {
    let activity = Activity {
        hop: 1600,
        voice: vec![0.9; 120],
        frames: 192_000,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, 192_000],
        None,
        &Params::DEFAULT,
    );
    let mut a = raw(&[(0, "我先"), (5000, "说完。")]).utterances.remove(0);
    a.end_ms = 10_000;
    a.speaker = Some(4);
    let mut b = raw(&[(1000, "等等。")]).utterances.remove(0);
    b.start_ms = 1000;
    b.end_ms = 2000;
    b.speaker = Some(7);
    let done = [Raw {
        utterances: vec![a, b],
        ..Default::default()
    }];
    let times: Vec<_> = merge(&plan, &done, Precision::Sentence)
        .segments
        .iter()
        .map(|s| (s.speaker.clone().unwrap(), s.start_ms, s.end_ms))
        .collect();
    assert_eq!(times, [("S1".into(), 0, 10_000), ("S2".into(), 1000, 2000)]);
}
