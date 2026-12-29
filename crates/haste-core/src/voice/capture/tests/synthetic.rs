use super::*;
use std::os::windows::process::CommandExt;
use std::process::Command;

// Render a fixed English phrase into memory with Windows' offline synthesizer.
// No speaker output, microphone, downloaded fixture or persisted recording.
fn synthetic_speech() -> Vec<i16> {
    let powershell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let output = Command::new(powershell)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .arg(r#"
            $ErrorActionPreference = 'Stop'
            Add-Type -AssemblyName System.Speech
            $s = [System.Speech.Synthesis.SpeechSynthesizer]::new()
            $pcm = [System.IO.MemoryStream]::new()
            $fmt = [System.Speech.AudioFormat.SpeechAudioFormatInfo]::new(16000,
                [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,
                [System.Speech.AudioFormat.AudioChannel]::Mono)
            $s.SetOutputToAudioStream($pcm, $fmt)
            $voice = $s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq 'en' } | Select-Object -First 1
            if (!$voice) { throw 'No installed English speech voice' }
            $s.SelectVoice($voice.VoiceInfo.Name)
            $s.Speak('Open settings.')
            $s.Dispose()
            $bytes = $pcm.ToArray()
            [Console]::OpenStandardOutput().Write($bytes, 0, $bytes.Length)
        "#)
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.stdout.is_empty() && output.stdout.len() % 2 == 0);
    output
        .stdout
        .chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]))
        .collect()
}

#[tokio::test]
#[ignore = "requires HASTE_TEST_SYNTHETIC=1, installed Parakeet and an offline English Windows voice"]
async fn synthetic_speech_latency() {
    assert_eq!(std::env::var("HASTE_TEST_SYNTHETIC").as_deref(), Ok("1"));
    let pcm = synthetic_speech();
    let engine = LocalVoiceEngine::new(None);
    let cold = Instant::now();
    engine.warm_up().await.unwrap();
    let resident = engine.model.resident();
    eprintln!(
        "load {:?}; backend {}; fixture {:.2}s",
        cold.elapsed(),
        resident.upgrade().unwrap().model.backend(),
        pcm.len() as f64 / 16000.0
    );
    let mut release_times = [Duration::ZERO; 5];
    for (pass, latency) in release_times.iter_mut().enumerate() {
        let (callback, input) = oneshot::channel();
        let start = Instant::now();
        let capture = engine.start_with(
            mpsc::unbounded_channel().0,
            None,
            move |recorder, samples, _| {
                recorder.record(
                    samples,
                    TARGET_SAMPLE_RATE,
                    1,
                    SampleFormat::I16,
                    |input, errors, _| {
                        assert!(callback.send(input).is_ok());
                        Ok(errors)
                    },
                )?;
                Ok(())
            },
        );
        // Deliver 10 ms callbacks on the audio clock, not as one burst on stop.
        let play = async {
            let mut input = input.await.unwrap();
            let clock = tokio::time::Instant::now();
            for (i, packet) in pcm.chunks(160).enumerate() {
                tokio::time::sleep_until(clock + Duration::from_millis((i as u64 + 1) * 10)).await;
                input.push(packet, |v| v as u32);
            }
            Instant::now()
        };
        let (_, released) = tokio::join!(
            async {
                capture.await.unwrap();
                eprintln!("ready {:?}", start.elapsed());
            },
            play
        );
        let result = engine.stop().await.unwrap();
        *latency = released.elapsed();
        eprintln!("pass {} release to transcript: {:?}", pass + 1, latency);
        let StopOutcome::Transcript(text) = result else {
            panic!("no transcript");
        };
        let normalized: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
        assert!(normalized.eq_ignore_ascii_case("opensettings"), "{text}");
        assert!(resident.ptr_eq(&engine.model.resident()));
    }
    release_times.sort_unstable();
    eprintln!(
        "warm release to transcript: median {:?}, p95 {:?}",
        release_times[2], release_times[4]
    );
}
