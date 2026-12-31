use super::*;
use crate::voice::{ActiveCapture, LocalVoiceEngine, StopOutcome, VoiceEngine};

mod room;
#[cfg(windows)]
mod synthetic;

#[test]
fn only_busy_open_can_retry_and_never_a_fourth_attempt() {
    let mut retries = 0;
    for kind in [
        ErrorKind::PermissionDenied,
        ErrorKind::DeviceChanged,
        ErrorKind::StreamInvalidated,
    ] {
        assert_eq!(open_retry(kind, &mut retries), None);
    }
    assert_eq!(retries, 0);
    let first = open_retry(ErrorKind::DeviceBusy, &mut retries).unwrap();
    assert!(open_retry(ErrorKind::DeviceBusy, &mut retries).unwrap() > first);
    assert_eq!(open_retry(ErrorKind::DeviceBusy, &mut retries), None);
    assert_eq!(retries, 2);
}

fn resample(rate: u32, data: &[f32], packet: usize) -> Vec<Vec<f32>> {
    let (tx, rx) = std_mpsc::sync_channel(16);
    let mut resampler = Resampler::new(rate, &tx);
    for part in data.chunks(packet) {
        resampler.push(part).unwrap();
    }
    resampler.finish().unwrap();
    rx.try_iter().collect()
}

#[test]
fn resampling_keeps_first_sample_fractional_phase_and_partial_tail() {
    let chunks = resample(48_000, &[0.5; 4800], 479);
    assert!(chunks.into_iter().flatten().eq([0.5; 1600]));
    let ramp: Vec<_> = (0..4410).map(|n| n as f32 / 4410.0).collect();
    let whole = resample(44_100, &ramp, ramp.len());
    assert_eq!(whole, resample(44_100, &ramp, 13));
    assert_eq!(whole.iter().map(Vec::len).sum::<usize>(), 1600);
    assert!((whole[0][1] - 1.0 / 1600.0).abs() < 1e-7);
    assert_eq!(resample(8_000, &[0.0, 1.0], 1), [vec![0.0, 0.5, 1.0, 1.0]]);
}

#[test]
fn xruns_mark_the_right_packet_without_interpolating_across_a_gap() {
    let (tx, rx) = std_mpsc::sync_channel(1);
    let (mut input, mut errors, mut audio) = Audio::new(2, SampleFormat::U16, Some(8000));
    let mut resampler = Resampler::new(8000, &tx);
    input.push(&[32768u16, 49152], u32::from);
    for _ in 0..100 {
        errors.report(ErrorKind::Xrun.into());
    }
    errors.report(ErrorKind::RealtimeDenied.into());
    input.push(&[0u16, 32768], u32::from);
    audio.drain(Some(&mut resampler), |_| {}).unwrap();
    resampler.finish().unwrap();
    assert_eq!(rx.try_recv().unwrap(), [0.25, 0.25, -0.5, -0.5]);
}

#[test]
fn route_change_discards_queued_speech_instead_of_splicing_devices() {
    let (tx, rx) = std_mpsc::sync_channel(1);
    let (mut input, mut errors, mut audio) =
        Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    let mut resampler = Resampler::new(16_000, &tx);
    input.push(&[0.5; CHUNK], f32::to_bits);
    errors.report(ErrorKind::DeviceChanged.into());
    input.push(&[0.25; CHUNK], f32::to_bits);
    assert!(audio.drain(Some(&mut resampler), |_| {}).is_err());
    assert!(rx.try_recv().is_err());
}

#[test]
fn burst_delivery_with_repeated_xruns_preserves_every_sample() {
    let (tx, rx) = std_mpsc::sync_channel(16);
    let (mut input, mut errors, mut audio) =
        Audio::new(1, SampleFormat::I16, Some(TARGET_SAMPLE_RATE));
    let mut resampler = Resampler::new(16_000, &tx);
    for burst in 0..50 {
        let packet = |start: usize| std::array::from_fn::<_, 160, _>(|i| (start + i) as i16);
        input.push(&packet(burst * 320), |v| v as u32);
        errors.report(ErrorKind::Xrun.into());
        input.push(&packet(burst * 320 + 160), |v| v as u32);
        audio.drain(Some(&mut resampler), |_| {}).unwrap();
    }
    resampler.finish().unwrap();
    assert_eq!(audio.queue.xruns.load(Ordering::Relaxed), 50);
    assert!(rx
        .try_iter()
        .flatten()
        .eq((0..16_000).map(|i| i as f32 / 32768.0)));
}

#[test]
fn partial_preview_neither_drops_nor_repeats_words_in_the_final_stream() {
    for count in [0, 1, 4, 5, 6, 12] {
        let (tx, rx) = std_mpsc::channel();
        for pair in (0..count).collect::<Vec<_>>().chunks(2) {
            tx.send(pair.iter().map(|&v| v as f32).collect()).unwrap();
        }
        drop(tx);
        let recording = Recording {
            mic: Some(thread::spawn(|| Ok(()))),
            cancel: CancelToken::new(),
            rx,
        };
        let mut audio = recording.prefix(5);
        assert_eq!(audio.len(), count.min(6));
        recording
            .feed(|chunk| {
                audio.extend_from_slice(chunk);
                Ok(())
            })
            .unwrap();
        assert!(audio.into_iter().eq((0..count).map(|v| v as f32)));
    }
}

#[test]
fn cold_isolation_keeps_the_onset_and_tail_even_if_released_before_it_loads() {
    // More 10 ms callbacks than the raw ring can hold, plus a short final block.
    let frames = (PACKETS + 64) * 160 + 23;
    let (released, closed) = std_mpsc::channel();
    let xruns = with_isolation(
        &CancelToken::new(),
        |samples| {
            let (mut input, mut errors, mut audio) = Audio::new(1, SampleFormat::I16, None);
            let mut resampler = Resampler::new(TARGET_SAMPLE_RATE, samples);
            for start in (0..frames).step_by(160) {
                let packet = std::array::from_fn::<_, 160, _>(|i| (start + i) as i16);
                if start == PACKETS * 160 {
                    errors.report(ErrorKind::Xrun.into());
                }
                input.push(&packet[..160.min(frames - start)], |v| v as u32);
                audio.drain(Some(&mut resampler), |_| panic!("unfiltered level"))?;
            }
            resampler.finish()?;
            released.send(()).unwrap();
            Ok(audio.queue.xruns.load(Ordering::Relaxed))
        },
        move |blocks, _| {
            closed.recv_timeout(START_TIMEOUT).unwrap();
            assert!(blocks
                .iter()
                .flatten()
                .eq((0..frames).map(|i| i as i16 as f32 / 32768.0)));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(xruns, 1);
}

#[test]
fn overloaded_callback_and_decoder_fail_instead_of_returning_a_truncated_command() {
    let (tx, rx) = std_mpsc::sync_channel(1);
    let (mut input, _, mut audio) = Audio::new(2, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    let mut resampler = Resampler::new(16_000, &tx);
    for _ in 0..PACKETS {
        input.push(&[0.5, 0.5], f32::to_bits);
    }
    input.push(&[1.0; 8], f32::to_bits);
    let error = audio.drain(Some(&mut resampler), |_| {}).unwrap_err();
    assert!(error.message.contains("lost 4 audio frames"));
    assert!(rx.try_recv().is_err());

    let mut resampler = Resampler::new(16_000, &tx);
    resampler.push(&[0.5; CHUNK + 1]).unwrap();
    let error = resampler.finish().unwrap_err();
    assert!(error.message.contains("fell behind"));
    assert_eq!(rx.try_recv().unwrap(), vec![0.5; CHUNK]);
}

#[test]
fn ring_wraps_and_splits_oversized_callbacks_on_whole_frames() {
    let (tx, rx) = std_mpsc::sync_channel(4);
    let (mut input, _, mut audio) = Audio::new(3, SampleFormat::I16, Some(TARGET_SAMPLE_RATE));
    let mut resampler = Resampler::new(16_000, &tx);
    for _ in 0..PACKETS - 1 {
        input.push(&[0i16, 0, 0], |v| v as u32);
    }
    audio.drain(Some(&mut resampler), |_| {}).unwrap();
    let data = [-16384i16, -8192, 0].repeat(700);
    input.push(&data, |v| v as u32);
    audio.drain(Some(&mut resampler), |_| {}).unwrap();
    resampler.finish().unwrap();
    let result = rx.try_recv().unwrap();
    assert_eq!(result[..PACKETS - 1], [0.0; PACKETS - 1]);
    assert_eq!(result[PACKETS - 1..], [-0.25; 700]);
}

#[test]
fn a_sleeping_microphone_is_distinct_from_a_stalled_recording() {
    let (_input, _errors, mut audio) = Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    audio.name = "Desk".into();
    audio.last_packet -= STALE;
    audio.drain(None, |_| panic!("no packet")).unwrap();
    audio.last_packet -= FIRST_PACKET - STALE;
    let error = audio.drain(None, |_| panic!("no packet")).unwrap_err();
    assert!(error.message.contains("Desk") && error.message.contains("no audio"));
    assert!(error.fix.is_some());
}

#[test]
fn silent_packets_keep_the_stream_alive_but_a_stalled_driver_aborts_the_hold() {
    let (mut input, _errors, mut audio) =
        Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    audio.last_packet -= STALE;
    input.push(&[0.0; 160], f32::to_bits);
    let mut level = None;
    audio.drain(None, |v| level = Some(v)).unwrap();
    assert_eq!(level, Some(VoiceLevel::default()));
    audio.last_packet -= STALE;
    let error = audio.drain(None, |_| {}).unwrap_err();
    assert!(error.message.contains("stopped delivering audio"));
    assert!(error.fix.is_some());
}

#[test]
fn preview_only_emits_levels_until_stopped_or_disconnected() {
    for disconnect in [true, false] {
        let (mut input, _errors, mut audio) =
            Audio::new(2, SampleFormat::I32, Some(TARGET_SAMPLE_RATE));
        input.push(&[i32::MAX, 0].repeat(160), |word| word as u32);
        let (tx, stop) = std_mpsc::channel();
        let mut sender = Some(tx);
        let mut peak = 0.0;
        audio
            .preview(
                |level| {
                    peak = level.amplitude;
                    let tx = sender.take().unwrap();
                    if !disconnect {
                        tx.send(()).unwrap();
                    }
                },
                &stop,
                Instant::now() + Duration::from_secs(10),
            )
            .unwrap();
        assert!(peak > 0.0 && peak <= 1.0);
    }
}

#[test]
fn expired_preview_never_forwards_queued_audio() {
    let (mut input, _errors, mut audio) =
        Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    input.push(&[0.2; 160], f32::to_bits);
    let (_tx, stop) = std_mpsc::channel();
    let mut levels = Vec::new();
    audio
        .preview(|v| levels.push(v), &stop, Instant::now())
        .unwrap();
    assert!(levels.is_empty());
}

#[test]
fn bad_float_samples_cannot_poison_the_meter_or_reach_the_decoder() {
    let (tx, rx) = std_mpsc::sync_channel(1);
    let (mut input, _errors, mut audio) =
        Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
    let mut resampler = Resampler::new(16_000, &tx);
    input.push(&[f32::NAN; CHUNK], f32::to_bits);
    assert!(audio
        .drain(Some(&mut resampler), |_| panic!("invalid level"))
        .is_err());
    assert!(rx.try_recv().is_err());
}

// Simulate a callback that is still in flight when the stop arrives.
struct FinalPacket(Input, f32);

impl Drop for FinalPacket {
    fn drop(&mut self) {
        self.0.push(&[self.1; 31], f32::to_bits);
    }
}

#[tokio::test]
async fn consecutive_captures_drain_on_stop_and_discard_on_cancel() {
    let engine = LocalVoiceEngine::new(None);
    for (value, cancel) in [(0.25, false), (0.5, true), (0.75, false)] {
        let (tx, rx) = std_mpsc::channel();
        let capture = ActiveCapture::begin(mpsc::unbounded_channel().0, move |recorder| {
            let recording = recorder.start(move |recorder, samples| {
                recorder.record(samples, 16_000, 1, SampleFormat::F32, |mut input, _, _| {
                    input.push(&[value], f32::to_bits);
                    Ok(FinalPacket(input, value))
                })?;
                Ok(())
            })?;
            recording.feed(|pcm| {
                tx.send(pcm.to_vec()).unwrap();
                Ok(())
            })?;
            Ok(StopOutcome::NoSpeech)
        })
        .await
        .unwrap();
        *engine.active.lock().await = Some(capture);
        if cancel {
            engine.cancel().await.unwrap();
            assert!(rx.try_recv().is_err());
        } else {
            engine.stop().await.unwrap();
            assert_eq!(rx.into_iter().collect::<Vec<_>>(), [vec![value; 32]]);
        }
    }
}

#[test]
fn releasing_a_sleeping_input_closes_it_without_accepting_late_audio() {
    for late_packet in [false, true] {
        let marks = Arc::new(CaptureMarks::default());
        let (ready, mut started) = oneshot::channel();
        let (tx, rx) = std_mpsc::sync_channel(1);
        let recorder = Recorder {
            isolate: false,
            marks: Some(marks.clone()),
            ready,
            stop: std_mpsc::channel().1,
            cancel: CancelToken::new(),
            updates: mpsc::unbounded_channel().0,
        };
        let submitted = Instant::now();
        let error = recorder
            .record(&tx, 16_000, 1, SampleFormat::F32, |mut input, _, audio| {
                audio.name = "Camera".into();
                marks.submitted.set(submitted - POLL).unwrap();
                if late_packet {
                    input.push(&[0.5; 320], f32::to_bits);
                }
                Ok(input)
            })
            .unwrap_err();
        assert!(error.message.contains("Camera") && error.message.contains("no audio"));
        assert!(submitted.elapsed() < FIRST_PACKET);
        assert!(matches!(
            started.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn short_hold_marks_the_first_packet_and_speech_even_after_preview_closes() {
    let marks = Arc::new(CaptureMarks::default());
    let observed = marks.clone();
    let (ready, started) = oneshot::channel();
    let (stop, stop_rx) = std_mpsc::channel();
    let recorder = Recorder {
        isolate: false,
        marks: Some(marks.clone()),
        ready,
        stop: stop_rx,
        cancel: CancelToken::new(),
        updates: mpsc::unbounded_channel().0,
    };
    let recording = recorder
        .start(move |recorder, samples| {
            recorder.record(
                samples,
                TARGET_SAMPLE_RATE,
                1,
                SampleFormat::F32,
                |mut input, _, _| {
                    input.push(&[], f32::to_bits);
                    assert!(observed.first_audio.get().is_none());
                    input.push(&[0.0; 320], f32::to_bits);
                    assert!(observed.first_audio.get().is_some());
                    let syllable = std::array::from_fn::<_, 640, _>(|i| {
                        let gain = if i < 320 { 0.01 } else { 0.03 };
                        gain * (std::f32::consts::TAU * i as f32 / 80.0).sin()
                    });
                    input.push(&syllable, f32::to_bits);
                    observed.submitted.set(Instant::now()).unwrap();
                    Ok(input)
                },
            )?;
            Ok(())
        })
        .unwrap();
    tokio::time::timeout(START_TIMEOUT, started)
        .await
        .unwrap()
        .unwrap();
    let released = Instant::now();
    stop.send(()).unwrap();
    assert!(*marks.first_audio.get().unwrap() <= released);
    assert!(marks.speech.get().is_none());

    // A cold decoder can start consuming the buffered audio after release.
    let mut activity = SpeechActivity::new(Some(&marks));
    recording
        .feed(|pcm| {
            activity.observe(pcm);
            Ok(())
        })
        .unwrap();
    assert!(*marks.speech.get().unwrap() >= released);
}

#[tokio::test]
async fn release_and_decoder_failure_both_close_the_mic_during_decoder_setup() {
    for failed in [false, true] {
        let (ready, started) = oneshot::channel();
        let (stop, stop_rx) = std_mpsc::channel();
        let (closed, done) = oneshot::channel();
        let recorder = Recorder {
            isolate: false,
            marks: None,
            ready,
            stop: stop_rx,
            cancel: CancelToken::new(),
            updates: mpsc::unbounded_channel().0,
        };
        let recording = recorder
            .start(move |recorder, samples| {
                recorder.record(samples, 16_000, 1, SampleFormat::F32, |mut input, _, _| {
                    input.push(&[0.25; 17], f32::to_bits);
                    Ok(FinalPacket(input, 0.5))
                })?;
                closed.send(()).unwrap();
                Ok(())
            })
            .unwrap();
        // Don't attach a consumer until the mic has already stopped.
        tokio::time::timeout(START_TIMEOUT, started)
            .await
            .unwrap()
            .unwrap();
        if failed {
            drop(recording);
            assert!(done.await.is_ok());
        } else {
            stop.send(()).unwrap();
            tokio::time::timeout(START_TIMEOUT, done)
                .await
                .unwrap()
                .unwrap();
            let mut pcm = Vec::new();
            recording
                .feed(|chunk| {
                    pcm.extend_from_slice(chunk);
                    Ok(())
                })
                .unwrap();
            assert_eq!(pcm[..17], [0.25; 17]);
            assert_eq!(pcm[17..], [0.5; 31]);
        }
    }
}

#[tokio::test]
async fn terminal_stream_error_survives_shutdown_instead_of_becoming_no_speech() {
    let (tx, rx) = oneshot::channel();
    let mut capture = ActiveCapture::begin(mpsc::unbounded_channel().0, move |recorder| {
        let recording = recorder.start(move |recorder, samples| {
            recorder.record(
                samples,
                16_000,
                1,
                SampleFormat::F32,
                |mut input, errors, _| {
                    input.push(&[0.0], f32::to_bits);
                    assert!(tx.send(errors).is_ok());
                    Ok(())
                },
            )?;
            Ok(())
        })?;
        recording.feed(|_| panic!("a failed stream must not deliver samples"))?;
        Ok(StopOutcome::NoSpeech)
    })
    .await
    .unwrap();
    let mut errors = rx.await.unwrap();
    errors.report(cpal::Error::with_message(
        ErrorKind::DeviceNotAvailable,
        "device unplugged",
    ));
    errors.report(ErrorKind::StreamInvalidated.into());
    let _ = capture.stop.send(());
    assert!(capture
        .result()
        .await
        .unwrap_err()
        .message
        .contains("device unplugged"));
}

#[tokio::test]
#[ignore = "requires HASTE_TEST_PCM (16 kHz mono s16le), HASTE_TEST_EXPECT and installed Parakeet"]
async fn repeated_pcm_transcription() {
    let path = std::env::var_os("HASTE_TEST_PCM").expect("set HASTE_TEST_PCM");
    let expected = std::env::var("HASTE_TEST_EXPECT").expect("set HASTE_TEST_EXPECT");
    let bytes = std::fs::read(path).unwrap();
    let (samples, remainder) = bytes.as_chunks::<2>();
    assert!(remainder.is_empty(), "incomplete s16le sample");
    let pcm: Arc<[i16]> = samples.iter().copied().map(i16::from_le_bytes).collect();
    assert!(
        !pcm.is_empty() && pcm.len() <= PACKETS * PACKET_SAMPLES,
        "use a short (up to 16s) spoken fixture"
    );
    let normalize = |text: &str| {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    assert!(!normalize(&expected).is_empty());
    let engine = LocalVoiceEngine::new(None);
    let mut cached = None;
    for pass in 1..=2 {
        let pcm = pcm.clone();
        let start = Instant::now();
        engine
            .start_with(
                mpsc::unbounded_channel().0,
                None,
                move |recorder, samples, _| {
                    recorder.record(samples, 16_000, 1, SampleFormat::I16, |mut input, _, _| {
                        input.push(&pcm, |v| v as u32);
                        Ok(input)
                    })?;
                    Ok(())
                },
            )
            .await
            .unwrap();
        let ready = start.elapsed();
        let StopOutcome::Transcript(actual) = engine.stop().await.unwrap() else {
            panic!("no speech detected");
        };
        eprintln!(
            "PCM pass {pass}: ready {ready:?}, total {:?}",
            start.elapsed()
        );
        assert_eq!(
            normalize(&actual),
            normalize(&expected),
            "transcript: {actual}"
        );
        let model = engine.model.resident();
        assert!(std::sync::Weak::ptr_eq(
            cached.get_or_insert_with(|| model.clone()),
            &model
        ));
    }
}

#[tokio::test]
#[ignore = "opens the configured microphone twice; requires HASTE_TEST_MIC=1"]
async fn microphone_stability() {
    assert!(
        std::env::var("HASTE_TEST_MIC").as_deref() == Ok("1"),
        "set HASTE_TEST_MIC=1 to allow microphone access"
    );
    let settings = crate::storage::Settings::load();
    let preferred = settings.microphone;
    let avoid_bluetooth = settings.avoid_bluetooth;
    for pass in 1..=2 {
        let preferred = preferred.clone();
        let (updates, mut events) = mpsc::unbounded_channel();
        let (counts, received) = oneshot::channel();
        let (report, flags) = oneshot::channel();
        let pressed = Instant::now();
        let mut capture = ActiveCapture::begin(updates, move |recorder| {
            let mut frames = 0;
            let recording = recorder.start(move |recorder, samples| {
                report
                    .send(recorder.microphone(preferred.as_deref(), avoid_bluetooth, samples)?)
                    .unwrap();
                Ok(())
            })?;
            // Discard each in-memory chunk immediately. No model, file or transcript.
            recording.feed(|chunk| {
                frames += chunk.len();
                Ok(())
            })?;
            counts.send(frames).unwrap();
            Ok(StopOutcome::NoSpeech)
        })
        .await
        .unwrap();
        let ready = pressed.elapsed();
        let start = Instant::now();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let elapsed = start.elapsed();
        let _ = capture.stop.send(());
        capture.result().await.unwrap();
        let levels = std::iter::from_fn(|| events.try_recv().ok())
            .filter(|event| matches!(event, VoiceUpdate::Level(_)))
            .count();
        let frames = received.await.unwrap();
        let xruns = flags.await.unwrap();
        eprintln!("capture {pass}: mic ready in {ready:?}, {levels} level updates, {xruns} device flags, {frames} PCM frames in {elapsed:?}");
        assert!(levels > 0, "no microphone buffers arrived");
        // Bluetooth WASAPI can flag the second packet of a burst even when
        // both arrive intact. Check delivered PCM against the hold duration,
        // allowing two 10 ms packet periods at the start/stop boundaries.
        let delivered = Duration::from_secs_f64(frames as f64 / TARGET_SAMPLE_RATE as f64);
        assert!(
            delivered.abs_diff(elapsed) <= Duration::from_millis(20),
            "expected {elapsed:?} of audio, received {delivered:?}"
        );
    }
}
