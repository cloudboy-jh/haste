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
    let mut stream = Stream::new().unwrap();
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
fn confident_speech_reaches_meter_and_decoder_on_the_same_block() {
    let mut stream = Stream::new().unwrap();
    let clean = std::array::from_fn(|i| 0.01 * (i as f32 * 0.4).sin());
    let mut sent = Vec::new();
    for i in 0..3 {
        stream.received += BLOCK;
        let mut meter = 0.0;
        stream
            .forward(
                &clean,
                &[if i == 0 { 0.1 } else { 0.98 }; BLOCK / HOP],
                false,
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
