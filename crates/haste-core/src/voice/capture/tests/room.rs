//! Optional acoustic regression test. Supply independent 16 kHz mono f32le
//! recordings: the same phrase in different conditions, noise alone and a
//! second talker at matched RMS. No live mic or device output.
use super::*;
use std::path::Path;

fn read(dir: &Path, name: &str) -> Vec<f32> {
    let bytes = std::fs::read(dir.join(format!("{name}.f32"))).unwrap();
    let (samples, remainder) = bytes.as_chunks::<4>();
    assert!(remainder.is_empty(), "incomplete f32le sample");
    samples.iter().copied().map(f32::from_le_bytes).collect()
}

async fn transcribe(engine: &LocalVoiceEngine, pcm: Arc<[f32]>, isolate: bool) -> StopOutcome {
    let (updates, mut events) = mpsc::unbounded_channel();
    let start = Instant::now();
    // Set both the mic filter and the matching decoder gate for this pass.
    let mut plan = crate::voice::compute::Plan::resolve(None).unwrap();
    plan.isolate = isolate;
    let capture = engine
        .capture(plan, updates, None, move |recorder, samples, _| {
            recorder.record(
                samples,
                TARGET_SAMPLE_RATE,
                1,
                SampleFormat::F32,
                |mut input, _, _| {
                    input.push(&pcm, f32::to_bits);
                    Ok(input)
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let ready = start.elapsed();
    *engine.active.lock().await = Some(capture);
    let outcome = engine.stop().await.unwrap();
    let mut peak = 0.0_f32;
    while let Ok(event) = events.try_recv() {
        if let VoiceUpdate::Level(v) = event {
            peak = peak.max(v.amplitude);
        }
    }
    eprintln!(
        "isolate={isolate} ready={ready:?} elapsed={:?} peak={peak:.3} {outcome:?}",
        start.elapsed()
    );
    outcome
}

#[tokio::test]
#[ignore = "requires HASTE_TEST_ROOM with labeled clips, fresh HASTE_DATA_DIR and installed Parakeet"]
async fn room_speech() {
    let dir = std::path::PathBuf::from(std::env::var_os("HASTE_TEST_ROOM").unwrap());
    assert_eq!(crate::storage::data_dir(), dir.join("scratch"));
    let engine = LocalVoiceEngine::new(None);
    engine.warm_up().await.unwrap();
    let mut failures = Vec::new();
    let mut cases = vec![("silence", vec![0.0; 16_000], false)];
    for name in [
        "typing_only",
        "cafe_only",
        "music_only",
        "other",
        "target",
        "whisper",
        "typing",
        "cafe",
        "music",
        "mix",
    ] {
        cases.push((name, read(&dir, name), !name.ends_with("_only")));
    }
    // A foreground talker with conversation 12 dB below them.
    let foreground = read(&dir, "target")
        .iter()
        .zip(read(&dir, "other"))
        .map(|(near, far)| near + 0.25 * far)
        .collect();
    cases.push(("conversation", foreground, true));
    let mut quiet = read(&dir, "target");
    for sample in &mut quiet {
        *sample *= 0.02;
    }
    cases.push(("quiet", quiet, true));
    let cases: Vec<_> = cases
        .into_iter()
        .map(|(n, data, speech)| (n, Arc::<[f32]>::from(data), speech))
        .collect();
    let mut reference = String::new();
    for &(name, ref pcm, _) in &cases {
        eprint!("{name} ");
        let result = transcribe(&engine, pcm.clone(), false).await;
        if name == "target" {
            let StopOutcome::Transcript(text) = result else {
                panic!("no reference speech")
            };
            reference = text;
        }
    }
    let words = |text: &str| {
        text.split_whitespace()
            .map(|word| {
                word.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .collect::<Vec<_>>()
    };
    let reference = words(&reference);
    for &(name, ref pcm, positive) in &cases {
        eprint!("foreground {name} ");
        let outcome = transcribe(&engine, pcm.clone(), true).await;
        if (outcome != StopOutcome::NoSpeech) != positive {
            failures.push(("foreground", name));
        }
        // A single microphone can't identify a particular person in an
        // equal-volume mixture. A different foreground talker is valid too.
        if matches!(name, "mix" | "other") {
            continue;
        }
        if let StopOutcome::Transcript(text) = outcome {
            let actual = words(&text);
            if actual.first() != reference.first() {
                failures.push(("lost onset", name));
            }
            if name == "conversation"
                && reference.iter().filter(|w| actual.contains(w)).count() * 4 < reference.len() * 3
            {
                failures.push(("competing words", name));
            }
        }
    }
    let preview = isolation::compare(&read(&dir, "target")[..64000]).unwrap();
    assert_eq!(preview.len(), 64000);
    assert!(preview.iter().any(|v| v.abs() > 0.01));
    assert!(
        failures.is_empty(),
        "incorrect speech decisions: {failures:?}"
    );
}
