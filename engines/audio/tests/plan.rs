use engine_audio::{
    plan::{Activity, Params, build},
    time::Origin,
};

#[test]
fn hysteresis_gap_filter_padding_and_range() {
    let activity = Activity {
        hop: 1600,
        voice: vec![0., 0.8, 0.4, 0., 0.8, 0.4, 0., 0., 0., 0.8, 0.],
        frames: 17_000,
    };
    let params = Params {
        min_speech_ms: 150,
        pad_ms: 50,
        ..Params::DEFAULT
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [2000, 17_000],
        None,
        &params,
    );
    assert_eq!(plan.pieces[0].frames, [2000, 17_000]);
    assert_eq!(plan.pieces[0].speech, [[2000, 10_400]]);
    assert!(
        build(
            &activity,
            "test",
            Origin::ZERO,
            [10_400, 14_400],
            None,
            &params
        )
        .pieces
        .is_empty()
    );
}

#[test]
fn packs_at_silence_and_overlaps_only_at_forced_cuts() {
    let activity = Activity {
        hop: 1600,
        voice: [
            vec![0.9; 8],
            vec![0.; 4],
            vec![0.9; 8],
            vec![0.; 4],
            vec![0.9; 120],
        ]
        .concat(),
        frames: 144 * 1600,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, activity.frames],
        Some(64_000),
        &Params::DEFAULT,
    );
    assert_eq!(plan.pieces[0].speech.len(), 2);
    assert_eq!(plan.pieces[0].cut, [None, None]);
    for piece in &plan.pieces {
        assert!(piece.frames[1] - piece.frames[0] <= 64_000);
    }
    for pair in plan.pieces.windows(2).skip(1) {
        let cut = pair[0].cut[1].unwrap();
        assert_eq!(pair[1].cut[0], Some(cut));
        assert_eq!(pair[0].frames[1], cut + 8000);
        assert_eq!(pair[1].frames[0], cut - 8000);
    }
    assert_eq!(plan.pieces.last().unwrap().frames[1], activity.frames);
}

#[test]
fn range_begins_during_hysteresis_and_partial_last_cell() {
    let activity = Activity {
        hop: 1600,
        voice: vec![0.8, 0.4, 0.4, 0.4],
        frames: 5500,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [2200, 5500],
        None,
        &Params {
            pad_ms: 0,
            ..Params::DEFAULT
        },
    );
    assert_eq!(plan.pieces[0].speech, [[2200, 5500]]);
}

#[test]
fn forced_cut_uses_low_probability_in_latter_half() {
    let mut voice = vec![0.95; 100];
    voice[29..=31].fill(0.4);
    let activity = Activity {
        hop: 1600,
        voice,
        frames: 160_000,
    };
    let plan = build(
        &activity,
        "test",
        Origin::ZERO,
        [0, activity.frames],
        Some(64_000),
        &Params::DEFAULT,
    );
    assert_eq!(plan.pieces[0].cut[1], Some(48_000));
    assert_eq!(plan.pieces[0].frames, [0, 56_000]);
    assert_eq!(plan.pieces[1].frames[0], 40_000);
}

#[test]
fn long_silence_splits_pieces() {
    for (silent, pieces) in [(80, 1), (120, 2)] {
        let activity = Activity {
            hop: 1600,
            voice: [vec![0.9; 10], vec![0.; silent], vec![0.9; 10]].concat(),
            frames: (20 + silent as u64) * 1600,
        };
        let plan = build(
            &activity,
            "test",
            Origin::ZERO,
            [0, activity.frames],
            Some(280 * 16_000),
            &Params::DEFAULT,
        );
        assert_eq!(plan.pieces.len(), pieces);
        assert!(plan.pieces.iter().all(|p| p.cut == [None, None]));
    }
}

/// 垫的边不算静音的一部分：隔多久看的是垫边以前。
#[test]
fn padding_does_not_shorten_the_silence() {
    for (silent, pieces) in [(625, 1), (626, 2), (640, 2)] {
        let activity = Activity {
            hop: 256,
            voice: [vec![0.9; 64], vec![0.; silent], vec![0.9; 64]].concat(),
            frames: (128 + silent as u64) * 256,
        };
        let plan = build(
            &activity,
            "test",
            Origin::ZERO,
            [0, activity.frames],
            Some(30 * 16_000),
            &Params::DEFAULT,
        );
        assert_eq!(plan.pieces.len(), pieces, "{silent}");
    }
}
