use super::*;

#[test]
fn adapts_to_background_without_a_calibration_pause() {
    let mut activity = Activity::default();
    for _ in 0..100 {
        assert!(!activity.observe(&[0.002; HOP], 0.05, false));
    }
    for _ in 0..10 {
        assert!(!activity.observe(&[0.002; HOP], 0.95, false));
    }
    assert!((0..8).any(|_| activity.observe(&[0.012; HOP], 0.95, false)));
    assert!(activity.observe(&[0.0; HOP], 0.0, false));
    for _ in 0..40 {
        activity.observe(&[0.0; HOP], 0.0, false);
    }
    assert!(!activity.observe(&[0.0; HOP], 0.0, false));
    let mut quiet = Activity::default();
    assert!((0..8).any(|_| quiet.observe(&[0.0003; HOP], 0.95, false)));
}

#[test]
fn silence_and_impulses_do_not_reach_the_meter_or_decoder_even_at_release() {
    let mut stream = Stream::new(None).unwrap();
    let mut input = [0.0; BLOCK];
    let mut emit = |_: usize, _: &[f32]| panic!("unconfirmed audio reached recognition");
    for i in 0..12 {
        input[7] = if i == 4 { 0.95 } else { 0.0 };
        stream
            .push(&input, &mut emit, |v| assert!(v.iter().all(|&x| x == 0.0)))
            .unwrap();
    }
    stream.finish(&input[..BLOCK - 3], &mut emit).unwrap();
    assert_eq!(stream.emitted, 13 * BLOCK - 3);
}

#[test]
fn a_quiet_whisper_can_straddle_two_blocks_but_a_short_rustle_cannot() {
    const FRAMES: usize = BLOCK / HOP;
    for duration in [4, 5] {
        let marks = CaptureMarks::default();
        let mut stream = Stream::new(Some(&marks)).unwrap();
        let mut sent = Vec::new();
        for block in 0..2 {
            // Three vowel hops before the boundary, the rest after it.
            let voiced = std::array::from_fn::<_, FRAMES, _>(|i| {
                (FRAMES - 3..FRAMES - 3 + duration).contains(&(block * FRAMES + i))
            });
            let clean = std::array::from_fn(|i| {
                if voiced[i / HOP] {
                    0.0003 * (i as f32 * 0.6).sin()
                } else {
                    0.0
                }
            });
            stream.received += BLOCK;
            stream
                .forward(
                    &clean,
                    &[0.0; FRAMES],
                    &voiced,
                    &mut |_, pcm| {
                        sent.extend_from_slice(pcm);
                        Ok(())
                    },
                    |_| {},
                )
                .unwrap();
            assert_eq!(!sent.is_empty(), duration == 5 && block == 1);
            assert_eq!(marks.speech.get().is_some(), duration == 5 && block == 1);
        }
        if duration == 5 {
            assert!(energy(&sent[..BLOCK - HOP]) > 0.0, "lost first syllable");
        }
    }
}

#[test]
fn preroll_cannot_mask_quiet_speech_or_turn_a_hum_into_speech() {
    for speech in [true, false] {
        let marks = CaptureMarks::default();
        let mut stream = Stream::new(Some(&marks)).unwrap();
        let tone = |frequency: f32, level: f32| {
            std::array::from_fn(|i| level * (frequency * i as f32).sin())
        };
        let bass = 0.04;
        let treble = 0.6;
        let before = tone(if speech { bass } else { treble }, 0.2);
        let after = tone(if speech { treble } else { bass }, 0.0003);
        let mut sent = false;
        for (clean, probability) in [(&before, 0.4), (&after, 0.99)] {
            stream.received += BLOCK;
            stream
                .forward(
                    clean,
                    &[probability; BLOCK / HOP],
                    &[false; BLOCK / HOP],
                    &mut |_, _| {
                        sent = true;
                        Ok(())
                    },
                    |_| {},
                )
                .unwrap();
        }
        assert_eq!(sent, speech);
        assert_eq!(marks.speech.get().is_some(), speech);
    }
}

#[test]
fn confident_speech_reaches_meter_and_decoder_on_the_same_block() {
    let mut stream = Stream::new(None).unwrap();
    let clean = std::array::from_fn(|i| 0.01 * (i as f32 * 0.4).sin());
    let mut sent = Vec::new();
    for i in 0..3 {
        stream.received += BLOCK;
        let mut meter = 0.0;
        stream
            .forward(
                &clean,
                &[if i == 0 { 0.1 } else { 0.98 }; BLOCK / HOP],
                &[false; BLOCK / HOP],
                &mut |start, pcm| {
                    assert_eq!(start, sent.len());
                    sent.extend_from_slice(pcm);
                    Ok(())
                },
                |pcm| meter = energy(pcm),
            )
            .unwrap();
        if i == 0 {
            assert_eq!(meter, 0.0);
            assert!(sent.is_empty());
        } else {
            assert!(meter > 0.0);
            assert_eq!(sent.len(), (i + 1) * BLOCK - HOP);
            assert_eq!(&sent[..BLOCK - HOP], &clean[HOP..]);
        }
    }
    stream
        .finish(&[0.0; 17], &mut |start, pcm| {
            assert_eq!(start, sent.len());
            sent.extend_from_slice(pcm);
            Ok(())
        })
        .unwrap();
    assert_eq!(sent.len(), 3 * BLOCK + 17);
}
