use engine_audio::{
    backend::{Raw, Utterance},
    merge::{Merged, merge},
    plan::{Activity, Params, Plan, build},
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
            "We said Hello, WORLD! again",
            false,
        ),
        ("气温低至", "气温低至-5°C", "气温低至-5°C", false),
        ("一共花了", "一共花了 $30", "一共花了 $30", false),
        ("他说你好世界", "你好世界。", "他说你好世界。", false),
        ("价格涨到 50", "价格涨到 50%", "价格涨到 50%", false),
        ("他说你好世界！", "你好世界。", "他说你好世界！", false),
        ("对对对", "对对对", "对对对对对对", true),
        ("他说你好", "你好 world", "他说你好你好 world", true),
        // 正负号不同就是两个数
        ("气温低至5", "气温低至-5度", "气温低至5气温低至-5度", true),
        ("气温低至−5", "气温低至-5度", "气温低至−5度", false),
        ("今天涨了+3", "今天涨了-3点", "今天涨了+3今天涨了-3点", true),
        ("请看第三章3-5", "第三章3-5页", "请看第三章3-5页", false),
        // 数字里的符号不同也是两个数；一样的只留一份，百分号跟着数走
        (
            "一共涨了3.5",
            "一共涨了35度",
            "一共涨了3.5一共涨了35度",
            true,
        ),
        (
            "一共花了30",
            "一共花了$30了",
            "一共花了30一共花了$30了",
            true,
        ),
        ("一共涨了5%", "一共涨了5了", "一共涨了5%一共涨了5了", true),
        ("一共涨了3.5%", "一共涨了3.5%了", "一共涨了3.5%了", false),
        ("一共花了1,000", "一共花了1000元", "一共花了1,000元", false),
        ("一共涨了5%", "一共涨了5%。", "一共涨了5%", false),
        ("里面有呃3", "里面有呃三种", "里面有呃3种", false),
        // 对得上的长度不止一种，去掉哪么长都可能删了真说过的话
        (
            "我知道我知道",
            "我知道我知道",
            "我知道我知道我知道我知道",
            true,
        ),
        (
            "他说不知道啊不知道",
            "不知道啊不知道呀",
            "他说不知道啊不知道不知道啊不知道呀",
            true,
        ),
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

/// 一个强切点，两片各听到自己那一段。交回计划、切点和右片起点（毫秒）。
fn one_cut() -> (Plan, u64, u64) {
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
    let cut = plan.pieces[0].cut[1].unwrap() / 16;
    let next = plan.pieces[1].frames[0] / 16;
    (plan, cut, next)
}

fn joined(m: &Merged) -> String {
    m.segments.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn a_word_timed_apart_across_the_cut_is_kept_and_marked() {
    let (plan, cut, next) = one_cut();
    let done = [
        raw(&[(cut - 280, "他"), (cut + 140, "不")]),
        raw(&[
            (cut - 260 - next, "他"),
            (cut - 140 - next, "不"),
            (cut + 940 - next, "去"),
        ]),
    ];
    let all = merge(&plan, &done, Precision::Sentence);
    assert_eq!(joined(&all), "他不不去");
    assert!(all.segments[0].seam);
}

#[test]
fn a_word_only_one_side_heard_is_kept() {
    let (plan, cut, next) = one_cut();
    for (left, right) in [
        (vec!["他", "", "去"], vec!["他", "不", "去"]),
        (vec!["他", "不", "去"], vec!["他", "", "去"]),
    ] {
        for shift in [0, 300] {
            let heard = |words: &[&'static str], from: u64| {
                let words: Vec<_> = (0..)
                    .zip(words)
                    .filter(|(_, w)| !w.is_empty())
                    .map(|(i, w)| (cut + shift - 300 + i * 150 - from, *w))
                    .collect();
                raw(&words)
            };
            let all = merge(
                &plan,
                &[heard(&left, 0), heard(&right, next)],
                Precision::Sentence,
            );
            assert_eq!(joined(&all), "他不去");
        }
    }
}

#[test]
fn numbers_with_different_signs_are_different_words() {
    let (plan, cut, next) = one_cut();
    let left = |number: &'static [&'static str]| {
        let words = [&["低至"], number].concat();
        raw(&(0..)
            .zip(words)
            .map(|(i, w)| (cut - 400 + i * 100, w))
            .collect::<Vec<_>>())
    };
    let right = |number: &'static [&'static str]| {
        let words = [&["低至"], number, &["度。"]].concat();
        raw(&(0..)
            .zip(words)
            .map(|(i, w)| (cut - 400 + i * 100 - next, w))
            .collect::<Vec<_>>())
    };
    for (a, b, want, seam) in [
        (&["5"][..], &["-5"][..], "低至5-5度。", true),
        (&["5"], &["-", "5"], "低至5-5度。", true),
        (&["-5"], &["5"], "低至-5 5度。", true),
        (&["-", "5"], &["-", "5"], "低至-5度。", false),
        (&["-5"], &["-5"], "低至-5度。", false),
        (&["-", "5"], &["-", "6"], "低至-5-6度。", true),
    ] {
        let all = merge(&plan, &[left(a), right(b)], Precision::Sentence);
        assert_eq!(joined(&all), want, "{a:?} {b:?}");
        assert_eq!(
            all.segments.iter().any(|s| s.seam),
            seam,
            "{a:?} {b:?}: {all:?}"
        );
    }
}

#[test]
fn a_sentence_without_word_times_is_marked_at_the_cut() {
    let (plan, cut, next) = one_cut();
    let whole = |start_ms, end_ms, text: &str| Raw {
        utterances: vec![Utterance {
            start_ms,
            end_ms,
            text: text.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    for (left, right, want) in [
        (
            whole(100, cut + 400, "他说明天见"),
            raw(&[(cut - 100 - next, "见。"), (cut + 900 - next, "好。")]),
            "他说明天见见。好。",
        ),
        (
            raw(&[(100, "他说明天"), (cut, "见")]),
            whole(0, 1500, "见。好。"),
            "他说明天见见。好。",
        ),
        (
            whole(100, cut + 400, "他说明天见"),
            whole(0, 1500, "见。好。"),
            "他说明天见见。好。",
        ),
        // 时间对得上的短句也说不准是不是同一声。
        (
            whole(cut - 200, cut + 50, "好。"),
            whole(cut - 150 - next, cut + 100 - next, "好。"),
            "好。好。",
        ),
    ] {
        let all = merge(&plan, &[left.clone(), right], Precision::Sentence);
        assert_eq!(joined(&all), want);
        assert!(all.segments.iter().any(|s| s.seam), "{all:?}");
        let part = merge(&plan, &[left], Precision::Sentence);
        assert!(all.segments.starts_with(&part.segments));
    }
}

#[test]
fn words_joined_across_the_cut_keep_their_space() {
    let (plan, cut, next) = one_cut();
    for (left, right, want) in [
        // 左片末词后的空格修掉了，对上的那个词用的是左片的
        (
            vec![(cut - 600, "in "), (cut - 200, "New")],
            vec![(cut - 200, "New "), (cut + 200, "York.")],
            "in New York.",
        ),
        (
            vec![(cut - 200, "New")],
            vec![(cut + 300, "York.")],
            "New York.",
        ),
        (
            vec![(cut - 200, "New")],
            vec![(cut + 900, "York.")],
            "New York.",
        ),
        (
            vec![(cut - 200, "用")],
            vec![(cut + 300, "Rust。")],
            "用Rust。",
        ),
        (vec![(cut - 200, "3.")], vec![(cut + 300, "14。")], "3.14。"),
        // 后一片听得出是两个数：断成两句
        (
            vec![(cut - 100, "3.")],
            vec![(cut - 100, "3. "), (cut + 50, "5 more.")],
            "3.|5 more.",
        ),
        (
            vec![(cut - 100, "2025.")],
            vec![
                (cut - 100, "2025. "),
                (cut + 50, "2026 "),
                (cut + 300, "begins."),
            ],
            "2025.|2026 begins.",
        ),
        // 用后一片的那个词，空格在前一片
        (
            vec![(cut + 50, "3. "), (cut + 200, "5 more.")],
            vec![(cut + 50, "3.")],
            "3.|5 more.",
        ),
    ] {
        let right: Vec<_> = right.into_iter().map(|(t, w)| (t - next, w)).collect();
        let all = merge(&plan, &[raw(&left), raw(&right)], Precision::Sentence);
        let texts: Vec<_> = all.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts.join("|"), want);
    }
}

/// 对上的一个数，后面是另一个数：两个之间的标点照分得开的那一片，不拼成一个。
#[test]
fn two_numbers_in_a_row_never_become_one() {
    let (plan, cut, next) = one_cut();
    for (left, right, after, want) in [
        ("3.", "三。", "5人", "3。|5人"),
        ("3.", "三、", "5和7", "3、5和7"),
        ("3.", "3、", "5和7", "3、5和7"),
        ("3.", "3，", "5人", "3，5人"),
        ("3.", "3,", "5人", "3,5人"),
        ("3.", "3。", "5人", "3。|5人"),
        ("3.", "3. ", "5人", "3.|5人"),
        ("3", "3、", "5人", "3、5人"),
        ("3：", "3，", "5人", "3，5人"),
        ("3-", "3、", "5人", "3、5人"),
        ("三", "三、", "五人", "三、五人"),
        ("3", "三、", "五人", "3、五人"),
        ("3.", "三", "、5人", "3.|、5人"),
    ] {
        // 下一个词离得近、离得远、已经出了重叠区
        for gap in [90, 400, 900] {
            let l = [(cut - 100, left)];
            let r = [(cut - 100 - next, right), (cut + gap - next, after)];
            let all = merge(&plan, &[raw(&l), raw(&r)], Precision::Sentence);
            let texts: Vec<_> = all.segments.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(texts.join("|"), want, "{left} {right} {after} {gap}");
            assert!(all.segments.iter().all(|s| !s.seam), "{left} {right}");
        }
    }
    // 反过来：对上的词用后一片的，前一个词只有前一片听到
    let l = [(cut - 200, "3."), (cut + 10, " 5人")];
    let r = [(cut + 10 - next, "5人")];
    let all = merge(&plan, &[raw(&l), raw(&r)], Precision::Sentence);
    let texts: Vec<_> = all.segments.iter().map(|s| s.text.trim()).collect();
    assert_eq!(texts, ["3.", "5人"]);
    // 句号单独成词的
    let l = [(cut - 200, "3"), (cut - 100, ".")];
    let r = [(cut - 200, "三。"), (cut + 200, "5人")].map(|(t, w)| (t - next, w));
    let all = merge(&plan, &[raw(&l), raw(&r)], Precision::Sentence);
    assert_eq!(joined(&all), "3。5人");
    // 本来就是一个数的照旧连着
    let l = [(cut - 100, "三"), (cut + 60, "十"), (cut + 200, "人")];
    let r = l.map(|(t, w)| (t - next, w));
    let all = merge(&plan, &[raw(&l), raw(&r)], Precision::Sentence);
    assert_eq!(joined(&all), "三十人");
}

#[test]
fn a_year_after_a_full_stop_starts_a_sentence() {
    let (plan, _, _) = one_cut();
    for (words, want) in [
        (
            vec![(0, "2025. "), (300, "2026 "), (600, "begins.")],
            vec!["2025. ", "2026 begins."],
        ),
        (vec![(0, "3."), (300, "14。")], vec!["3.14。"]),
    ] {
        let done = [raw(&words), Raw::default()];
        let all = merge(&plan, &done, Precision::Sentence);
        let got: Vec<_> = all.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(got, want);
    }
}

/// 真实文字加两片各自的时间误差（±0.3 秒）：真实的字一个不少、顺序不变；多出来的都标了切点。
#[test]
fn no_real_word_is_lost_whatever_the_timing_error() {
    timing_errors(false);
}

/// 同上，两片还各自随便把几个字并成一个词。并成的词跨进重叠区的，对面只听到后半个，多出来的可能没标。
#[test]
fn no_real_word_is_lost_when_pieces_split_words_differently() {
    timing_errors(true);
}

fn timing_errors(joins: bool) {
    let (plan, _, _) = one_cut();
    let mut state = 20261223u64;
    let mut next = |n: u64| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) % n
    };
    for case in 0..5_000 {
        // 字表越小，重复的字越多
        let alphabet: Vec<char> = "不去他想是对的好我要来会说有人在这那都也"
            .chars()
            .take([4, 8, 20][case % 3])
            .collect();
        let mut words = Vec::new();
        let mut at = next(300);
        while at < 6000 {
            words.push((
                at,
                alphabet[next(alphabet.len() as u64) as usize].to_string(),
            ));
            at += 100 + next(300);
        }
        let done: Vec<Raw> = plan
            .pieces
            .iter()
            .map(|p| {
                let [from, to] = p.frames.map(|f| f / 16);
                let mut last = 0;
                let mut heard: Vec<(u64, String)> = vec![];
                for (t, w) in words.iter().filter(|(t, _)| (from..to).contains(t)) {
                    last = last.max((t - from + next(601)).saturating_sub(300));
                    match heard.last_mut() {
                        Some((_, word)) if joins && next(3) == 0 => word.push_str(w),
                        _ => heard.push((last, w.clone())),
                    }
                }
                raw(&heard.iter().map(|(t, w)| (*t, &**w)).collect::<Vec<_>>())
            })
            .collect();
        let all = merge(&plan, &done, Precision::Sentence);
        let got = joined(&all);
        let mut rest = got.chars();
        for (t, w) in &words {
            assert!(
                rest.any(|c| w.starts_with(c)),
                "case {case}: {w} at {t} lost: {words:?}\n{got}"
            );
        }
        if !joins && got.chars().count() > words.len() {
            assert!(all.segments.iter().any(|s| s.seam), "case {case}: {got}");
        }
        for k in 0..2 {
            let part = merge(&plan, &done[..k], Precision::Sentence);
            assert!(all.segments.starts_with(&part.segments), "case {case}");
        }
    }
}

/// 只差原文写着的词间空格的不是同一句：都留着，标切点。
#[test]
fn words_that_differ_only_by_a_written_space_are_not_the_same() {
    let (plan, cut, next) = one_cut();
    let two = [(cut - 100, "now "), (cut + 100, "here")];
    let one = [(cut - 100, "nowhere")];
    let phrase = [(cut - 100, "now here")];
    let late = |words: &[(u64, &'static str)]| -> Vec<_> {
        words.iter().map(|(t, w)| (t - next, *w)).collect()
    };
    for (a, b, same) in [
        (&two[..], &one[..], false),
        (&one, &two, false),
        (&phrase, &one, false),
        (&two, &phrase, true),
        (&phrase, &two, true),
    ] {
        let all = merge(&plan, &[raw(a), raw(&late(b))], Precision::Sentence);
        let text = joined(&all);
        assert_eq!(text == "now here", same, "{a:?} {b:?}: {text}");
        assert_eq!(all.segments.iter().any(|s| s.seam), !same, "{a:?} {b:?}");
    }
    // 空格记在词头上、另一片刚好没听到前一个词：还是同一个词
    let l = raw(&[(cut - 700, "say"), (cut - 100, " hello")]);
    let r = raw(&[(cut - 100 - next, "hello")]);
    let all = merge(&plan, &[l, r], Precision::Sentence);
    assert_eq!(joined(&all).trim(), "say hello");
}

/// 两片听到的一样、拆词不同：只留一份，不标切点。
#[test]
fn the_same_words_split_differently_are_kept_once() {
    let (plan, cut, next) = one_cut();
    for (a, b, want) in [
        (&["3.", "5元"][..], &["3.5", "元"][..], "3.5元"),
        (&["¥3.", "5元"], &["¥", "3.5", "元"], "¥3.5元"),
        (&["3.5", "%的"], &["3.", "5%", "的"], "3.5%的"),
        (&["1,", "000人"], &["1,000", "人"], "1,000人"),
        (&["第3", "5页"], &["第", "35", "页"], "第35页"),
        (&["三", "十人"], &["三十", "人"], "三十人"),
        (&["知道"], &["知", "道"], "知道"),
        (&["不知", "道"], &["不", "知道"], "不知道"),
        (&["不", "知", "道"], &["不知道"], "不知道"),
        (&["用Rust", "写"], &["用", "Rust写"], "用Rust写"),
        (&["web", "site"], &["website"], "website"),
    ] {
        for (a, b) in [(a, b), (b, a)] {
            for shift in (0..=600).step_by(100) {
                for late in [0, 80] {
                    let heard = |words: &[&'static str], from: u64, tail: &'static str| {
                        // 按字数分 240 毫秒，词从它的头一个字起
                        let total = words.concat().chars().count() as u64;
                        let start = cut - 450 + shift - from;
                        let mut chars = 0;
                        let words = words.iter().map(|w| {
                            chars += w.chars().count() as u64;
                            let before = chars - w.chars().count() as u64;
                            (start + 100 + before * 240 / total, *w)
                        });
                        let mut words: Vec<_> = [(start, "共")].into_iter().chain(words).collect();
                        words.push((start + 360, tail));
                        raw(&words)
                    };
                    let done = [heard(a, 0, "吧"), heard(b, next - late, "吧。")];
                    let all = merge(&plan, &done, Precision::Sentence);
                    let text = joined(&all);
                    assert_eq!(
                        text.trim_end_matches('。'),
                        format!("共{want}吧"),
                        "{a:?} {b:?} {shift} {late}"
                    );
                    assert!(all.segments.iter().all(|s| !s.seam), "{a:?} {b:?}");
                }
            }
        }
    }
}

/// 拼起来一样、却不是同一声的，一个字不删。
#[test]
fn words_said_again_are_kept_however_they_are_split() {
    let (plan, cut, next) = one_cut();
    for (left, right, want) in [
        // 后一片没听到第二个「个」：前一片的「个」晚得多，不是「那个」里的
        (
            vec![(cut - 400, "那"), (cut + 300, "个")],
            vec![(cut - 400, "那个"), (cut - 200, "人")],
            "那个那个人",
        ),
        // 切在同一处的只能一组对一组：第二组差得太多
        (
            vec![(cut - 200, "不"), (cut - 100, "去")],
            vec![(cut - 200, "不"), (cut + 300, "去")],
            "不去去",
        ),
        // 两个数不是一个数
        (
            vec![(cut - 200, "3、"), (cut - 100, "5")],
            vec![(cut - 200, "35")],
            "3、5 35",
        ),
        // 说了两遍，两片拆得不同
        (
            vec![(cut - 300, "不去"), (cut - 60, "不"), (cut + 60, "去")],
            vec![(cut - 300, "不"), (cut - 180, "去"), (cut - 60, "不去")],
            "不去不去",
        ),
    ] {
        let right: Vec<_> = right.into_iter().map(|(t, w)| (t - next, w)).collect();
        let all = merge(&plan, &[raw(&left), raw(&right)], Precision::Sentence);
        assert_eq!(joined(&all), want);
    }
}

/// 数字里的符号（小数点、百分号、货币、冒号、斜线……）不同就是两个数：两边都留、标切点。
#[test]
fn numbers_that_differ_only_in_symbols_are_both_kept() {
    let (plan, cut, next) = one_cut();
    let at = |words: &[&'static str], from: u64, last: &'static str| {
        let words = [&["共"], words, &[last]].concat();
        let words: Vec<_> = (0..)
            .zip(words)
            .filter(|(_, w)| !w.is_empty())
            .map(|(i, w)| (cut - 300 + i * 60 - from, w))
            .collect();
        raw(&words)
    };
    let check = |a: &[&'static str], b: &[&'static str], same: bool| {
        for (a, b) in [(a, b), (b, a)] {
            let all = merge(
                &plan,
                &[at(a, 0, ""), at(b, next, "了。")],
                Precision::Sentence,
            );
            let (text, seam) = (joined(&all), all.segments.iter().any(|s| s.seam));
            let [a, b] = [a, b].map(|n| n.concat());
            if same {
                assert!(
                    text == format!("共{a}了。") || text == format!("共{b}了。"),
                    "{a} {b}: {text}"
                );
            } else {
                let rest = text.strip_prefix(&format!("共{a}")).unwrap_or_default();
                assert!(rest.trim_start().starts_with(&b), "{a} {b}: {text}");
            }
            assert_eq!(seam, !same, "{a} {b}: {all:?}");
        }
    };
    for (a, b) in [
        ("35", "3.5"),
        ("5", "5%"),
        ("5", "5 %"),
        ("5", "5‰"),
        ("5", "-5"),
        ("5", "¥5"),
        ("$5", "¥5"),
        ("5", "5€"),
        ("5", "±5"),
        ("5", "≥5"),
        ("5", "5°"),
        ("5", "5+"),
        ("5", ".5"),
        ("130", "1:30"),
        ("130", "1：30"),
        ("23", "2/3"),
        ("35", "3-5"),
        ("35", "3~5"),
        ("35", "3×5"),
        ("35", "3，5"),
        ("52", "5²"),
        ("123", "1.2.3"),
        ("1.23", "1.2.3"),
        ("1000", "1.000"),
        ("1000", "10,00"),
        ("-3.5", "3.5"),
        ("3.5%", "35%"),
    ] {
        check(&[a], &[b], false);
    }
    // 一个数拆成几个词的，照整个数比
    check(&["3", "5"], &["3", ".", "5"], false);
    check(&["5"], &["5", "%"], false);
    check(&["¥", "5"], &["5"], false);
    check(&["花¥", "5"], &["花", "5"], false);
    check(&["3."], &["3.5"], false);
    for (a, b) in [
        ("1,000", "1000"),
        ("1,234,567.5", "1234567.5"),
        ("３.５％", "3.5%"),
        ("￥5", "¥5"),
        ("5 %", "5%"),
        ("½", "1/2"),
        ("3，4", "3、4"),
        // 句子的标点不算数的一部分
        ("5", "5。"),
        ("5", "5."),
        ("5", "5,"),
        ("5", "5："),
        ("5", "5——"),
        ("5", "“5”"),
        ("3.5", "3.5。"),
        ("GPT-5", "GPT5"),
    ] {
        check(&[a], &[b], true);
    }
    check(&["3", ".", "5"], &["3", ".", "5"], true);
    check(&["-", "3.5", "%"], &["-", "3.5", "%"], true);
    // 两边拆成的词数不同，还是同一个数
    check(&["5%"], &["5", "%"], true);
    check(&["3.5"], &["3", ".", "5"], true);
    check(&["¥5"], &["¥", "5"], true);
    check(&["1,000"], &["1", "000"], true);
    check(&["-3.5", "%"], &["-", "3.5%"], true);
    // 同一个数写成汉字的；更大的数的一部分不算
    for (a, b) in [
        ("3", "三"),
        ("10", "十"),
        ("2", "两"),
        ("3种", "三种"),
        ("0", "零"),
    ] {
        check(&[a], &[b], true);
    }
    for (a, b) in [
        ("3", "四"),
        ("3", "十三"),
        ("3", "三十"),
        ("3", "三百"),
        ("3", "三点五"),
    ] {
        check(&[a], &[b], false);
        let split: Vec<_> = b.split_inclusive(|_| true).collect();
        check(&[a], &split, false);
    }
    // 去掉句末标点正好一个汉字数字才算；带别的数字、顿号、符号的都不算
    for (a, b) in [
        ("3", "三。"),
        ("3。", "三、"),
        ("3.", "三"),
        ("第3", "第三"),
    ] {
        check(&[a], &[b], true);
    }
    for (a, b) in [
        ("35", "三、五"),
        ("35", "三到五"),
        ("35", "三五"),
        ("5", "五%"),
        ("5", "五 %"),
        ("5", "-五"),
        ("5", "¥五"),
        ("5", "五€"),
        ("3", "三分之一"),
        ("3%", "百分之三"),
        // 都是汉字的也一样
        ("三十", "三十%"),
        ("三五", "三、五"),
    ] {
        check(&[a], &[b], false);
    }
    check(&["5"], &["五", "%"], false);
    check(&["5"], &["¥", "五"], false);
    check(&["35"], &["三", "、", "五"], false);
}

/// 照真录音里的：前一片的尾巴「3。」，后一片是「三种」；句子在接缝处完了，段尾不留接字用的空格。
#[test]
fn tails_at_the_cut_read_like_one_take() {
    let (plan, cut, next) = one_cut();
    for (left, right, want, seam) in [
        (
            vec![(cut - 180, "呃"), (cut + 120, "3。")],
            vec![(cut - 140, "呃"), (cut + 280, "三"), (cut + 580, "种。")],
            vec!["呃三种。"],
            false,
        ),
        (
            vec![(cut - 460, "that "), (cut - 40, "the.")],
            vec![
                (cut - 380, "that "),
                (cut - 20, "the "),
                (cut + 220, "zoom."),
            ],
            vec!["that the.", "zoom."],
            false,
        ),
        (
            vec![(cut - 600, "except "), (cut - 200, "some.")],
            vec![(cut + 220, "Input.")],
            vec!["except some.", "Input."],
            true,
        ),
    ] {
        let right: Vec<_> = right.into_iter().map(|(t, w)| (t - next, w)).collect();
        let all = merge(&plan, &[raw(&left), raw(&right)], Precision::Sentence);
        let texts: Vec<_> = all.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, want);
        for s in &all.segments {
            assert_eq!(s.seam, seam);
            let words: String = s.words.iter().map(|w| w.text.as_str()).collect();
            assert_eq!(s.text, words);
        }
    }
}

/// 两片都认对的数，不管落在切点哪里、各拆成几个词，都只留一份、连着、不标切点。
#[test]
fn a_number_heard_right_by_both_sides_stays_whole() {
    let (plan, cut, next) = one_cut();
    let splits: [&[&[&str]]; 5] = [
        &[&["3.5"], &["3.", "5"], &["3", ".", "5"]],
        &[&["-3.5%"], &["-", "3.5", "%"], &["-3.", "5%"]],
        &[&["1,000"], &["1,", "000"], &["1", ",", "000"]],
        &[&["1:30"], &["1:", "30"]],
        &[&["2008"], &["2", "0", "0", "8"]],
    ];
    for ways in splits {
        for (a, b) in ways.iter().flat_map(|a| ways.iter().map(move |b| (a, b))) {
            for shift in (0..=600).step_by(50) {
                for late in [0, 80] {
                    let start = cut - 450 + shift;
                    let heard = |number: &[&'static str], from: u64, tail: &'static str| {
                        let step = 200 / number.len() as u64;
                        let mut words = vec![(start - from, "涨")];
                        words.extend(
                            (0..)
                                .zip(number)
                                .map(|(i, w)| (start + 100 + i * step - from, *w)),
                        );
                        words.push((start + 330 - from, tail));
                        raw(&words)
                    };
                    let done = [heard(a, 0, "元"), heard(b, next - late, "元。")];
                    let all = merge(&plan, &done, Precision::Sentence);
                    let whole = a.concat();
                    let texts: Vec<_> = all.segments.iter().map(|s| s.text.as_str()).collect();
                    let want = [format!("涨{whole}元"), format!("涨{whole}元。")];
                    assert!(
                        matches!(texts[..], [t] if want.iter().any(|w| w == t)),
                        "{a:?} {b:?} {shift} {late}: {texts:?}"
                    );
                    assert!(!all.segments[0].seam, "{a:?} {b:?} {shift} {late}");
                }
            }
        }
    }
}
