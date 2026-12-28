//! Settings auditions share dictation's input path, never its decoder. Release
//! the microphone before playing anything back.
use super::*;
use crate::voice::{isolation, MicrophoneMode};
use cpal::traits::HostTrait;
use cpal::{FromSample, SizedSample};

/// Run on a worker, not the session actor. A stop message or a dropped sender
/// ends a level test normally and cancels comparison playback.
pub fn preview_microphone(
    preferred: Option<String>,
    avoid_bluetooth: bool,
    mode: MicrophoneMode,
    level: impl FnMut(VoiceLevel) + Send,
    stop: std_mpsc::Receiver<()>,
) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let stopped = || !matches!(stop.try_recv(), Err(std_mpsc::TryRecvError::Empty));
    let interrupted = || match mode {
        MicrophoneMode::Level => Ok(()),
        MicrophoneMode::Compare => Err(cancelled()),
    };
    if stopped() {
        return interrupted();
    }
    let mic = Microphone::resolve(preferred.as_deref(), avoid_bluetooth)?;
    if stopped() || (mode == MicrophoneMode::Level && Instant::now() >= deadline) {
        return interrupted();
    }
    let rate = mic.config.sample_rate;
    let (input, errors, mut audio) =
        Audio::new(mic.config.channels as usize, mic.format, Some(rate));
    let stream = mic.open(input, errors, &mut audio)?;
    audio.last_packet = Instant::now();
    if mode == MicrophoneMode::Level {
        return audio.preview(level, &stop, deadline);
    }
    let samples = capture_clip(&mut audio, rate, 4, level, &stop)?;
    drop(stream);
    audio.check_errors()?;
    drop(audio);
    if stopped() {
        return Err(cancelled());
    }
    let isolated = isolation::compare(&samples)?;
    play(samples, isolated, &stop)
}

fn cancelled() -> Error {
    Error::new("Microphone test cancelled.")
}

fn wait(stop: &std_mpsc::Receiver<()>, timeout: Duration) -> Result<()> {
    match stop.recv_timeout(timeout) {
        Err(std_mpsc::RecvTimeoutError::Timeout) => Ok(()),
        _ => Err(cancelled()),
    }
}

fn capture_clip(
    audio: &mut Audio,
    rate: u32,
    seconds: u64,
    mut level: impl FnMut(VoiceLevel),
    stop: &std_mpsc::Receiver<()>,
) -> Result<Vec<f32>> {
    // Count delivered audio, not device warm-up time. Bound a driver that
    // trickles packets too slowly to trigger the ordinary stale-input check.
    let deadline = Instant::now() + FIRST_PACKET + Duration::from_secs(seconds) + STALE;
    let count = seconds as usize * TARGET_SAMPLE_RATE as usize;
    let mut samples = Vec::with_capacity(count);
    let (tx, rx) = std_mpsc::sync_channel(256);
    let mut resampler = Resampler::new(rate, &tx);
    loop {
        wait(stop, POLL)?;
        if Instant::now() >= deadline {
            return Err(Error::new(
                "Microphone did not deliver enough audio in time.",
            ));
        }
        audio.drain(Some(&mut resampler), &mut level)?;
        for chunk in rx.try_iter() {
            let take = chunk.len().min(count - samples.len());
            samples.extend_from_slice(&chunk[..take]);
            if samples.len() == count {
                return Ok(samples);
            }
        }
        // A clip may end partway through a decoder chunk.
        if let Some(tail) = resampler.chunk.get(..count - samples.len()) {
            samples.extend_from_slice(tail);
            return Ok(samples);
        }
    }
}

const GAP: usize = TARGET_SAMPLE_RATE as usize / 2;

struct Playback {
    original: Vec<f32>,
    isolated: Vec<f32>,
    // Source position in units of 1 / output_rate samples.
    position: u64,
}

impl Playback {
    fn len(&self) -> usize {
        self.original.len() + GAP + self.isolated.len()
    }

    fn sample(&self, index: usize) -> f32 {
        if index < self.original.len() {
            self.original[index]
        } else if index < self.original.len() + GAP {
            0.0
        } else {
            let index = index - self.original.len() - GAP;
            self.isolated.get(index).copied().unwrap_or(0.0)
        }
    }

    // CPAL pre-fills the output with silence. Interpolate once per device
    // frame and duplicate across channels without allocating on the callback.
    fn fill<T: SizedSample + FromSample<f32>>(
        &mut self,
        data: &mut [T],
        channels: usize,
        rate: u32,
    ) -> bool {
        let rate = u64::from(rate);
        let end = self.len() as u64 * rate;
        if self.position >= end {
            return false;
        }
        for frame in data.chunks_exact_mut(channels) {
            let index = (self.position / rate) as usize;
            let fraction = (self.position % rate) as f32 / rate as f32;
            let a = self.sample(index);
            let value = a + (self.sample(index + 1) - a) * fraction;
            // CPAL's integer conversions require [-1, 1); +1 wraps on i24.
            frame.fill(T::from_sample(value.clamp(-1.0, 1.0_f32.next_down())));
            self.position += u64::from(TARGET_SAMPLE_RATE);
            if self.position >= end {
                break;
            }
        }
        true
    }
}

fn playback_error(error: cpal::Error) -> Error {
    Error::with_fix(
        format!("Could not play the microphone comparison: {error}"),
        "check the default speaker or headphone output and try again",
    )
}

fn play(original: Vec<f32>, isolated: Vec<f32>, stop: &std_mpsc::Receiver<()>) -> Result<()> {
    wait(stop, Duration::ZERO)?;
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| Error::new("Choose a default speaker or headphone output first."))?;
    let default = device.default_output_config().map_err(playback_error)?;
    let format = default.sample_format();
    let config: cpal::StreamConfig = default.into();
    let rate = config.sample_rate;
    let channels = config.channels as usize;
    if rate == 0 || channels == 0 {
        return Err(Error::new("Invalid default audio output format."));
    }
    let mut playback = Playback {
        original,
        isolated,
        position: 0,
    };
    let duration = Duration::from_secs_f64(playback.len() as f64 / TARGET_SAMPLE_RATE as f64);
    let finished = Arc::new(AtomicBool::new(false));
    let done = finished.clone();
    let mut drain_until = None;
    let (fatal, mut errors) = oneshot::channel();
    let mut fatal = Some(fatal);
    let on_error = move |error: cpal::Error| {
        if !matches!(error.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
            if let Some(tx) = fatal.take() {
                let _ = tx.send(error);
            }
        }
    };
    macro_rules! stream {
        ($sample:ty) => {
            device.build_output_stream(
                config,
                move |data: &mut [$sample], info| {
                    if !playback.fill(data, channels, rate) {
                        // Submission isn't playback. Wait for the device clock
                        // to reach the first wholly silent buffer before closing.
                        let time = info.timestamp();
                        if time.callback >= *drain_until.get_or_insert(time.playback) {
                            done.store(true, Ordering::Relaxed);
                        }
                    }
                },
                on_error,
                Some(START_TIMEOUT),
            )
        };
    }
    let stream = match format {
        SampleFormat::F32 => stream!(f32),
        SampleFormat::F64 => stream!(f64),
        SampleFormat::I8 => stream!(i8),
        SampleFormat::I16 => stream!(i16),
        SampleFormat::I24 => stream!(cpal::I24),
        SampleFormat::I32 => stream!(i32),
        SampleFormat::I64 => stream!(i64),
        SampleFormat::U8 => stream!(u8),
        SampleFormat::U16 => stream!(u16),
        SampleFormat::U24 => stream!(cpal::U24),
        SampleFormat::U32 => stream!(u32),
        SampleFormat::U64 => stream!(u64),
        _ => {
            return Err(Error::new(format!(
                "Unsupported audio output format: {format:?}"
            )))
        }
    }
    .map_err(playback_error)?;
    wait(stop, Duration::ZERO)?;
    stream.play().map_err(playback_error)?;
    let deadline = Instant::now() + duration + FIRST_PACKET;
    loop {
        wait(stop, POLL)?;
        if let Ok(error) = errors.try_recv() {
            return Err(playback_error(error));
        }
        if finished.load(Ordering::Relaxed) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::new("Audio output stopped responding."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preempted_setup_never_reports_a_completed_recording() {
        for disconnect in [false, true] {
            let (tx, stop) = std_mpsc::channel();
            if disconnect {
                drop(tx);
            } else {
                tx.send(()).unwrap();
            }
            let error = preview_microphone(
                None,
                false,
                MicrophoneMode::Compare,
                |_| panic!("meter"),
                stop,
            )
            .unwrap_err();
            assert!(error.message.contains("cancelled"));
        }
    }

    #[test]
    fn clip_keeps_the_partial_chunk_but_not_the_next_utterance() {
        let (mut input, _errors, mut audio) = Audio::new(2, SampleFormat::I16, Some(8_000));
        input.push(&[8192i16, 0].repeat(8_000), |word| word as u32);
        input.push(&[-8192i16, 0].repeat(100), |word| word as u32);
        let (_tx, stop) = std_mpsc::channel();
        let mut peak = 0.0_f32;
        let clip = capture_clip(
            &mut audio,
            8_000,
            1,
            |v| peak = peak.max(v.amplitude),
            &stop,
        )
        .unwrap();
        assert!(peak > 0.0);
        assert_eq!(clip.len(), 16_000);
        assert!(clip[..15_999].iter().all(|&v| v == 0.125));
        assert_eq!(clip[15_999], 0.0); // Interpolated boundary at 8 kHz.
    }

    #[test]
    fn stopping_mid_clip_discards_the_recorded_prefix() {
        let (mut input, _errors, mut audio) =
            Audio::new(1, SampleFormat::F32, Some(TARGET_SAMPLE_RATE));
        input.push(&[0.5; CHUNK], f32::to_bits);
        let (tx, stop) = std_mpsc::channel();
        let error = capture_clip(
            &mut audio,
            TARGET_SAMPLE_RATE,
            15,
            |_| tx.send(()).unwrap(),
            &stop,
        )
        .unwrap_err();
        assert!(error.message.contains("cancelled"));
    }

    #[test]
    fn full_scale_peaks_do_not_wrap_on_24_bit_outputs() {
        let mut playback = Playback {
            original: vec![1.0, -1.0],
            isolated: vec![],
            position: 0,
        };
        let mut data = [cpal::I24::new_unchecked(0); 2];
        playback.fill(&mut data, 1, TARGET_SAMPLE_RATE);
        assert_eq!(data.map(|v| v.inner()), [8_388_607, -8_388_608]);
    }

    #[test]
    fn comparison_keeps_phase_across_callbacks_and_plays_original_first() {
        let mut playback = Playback {
            original: vec![0.0, 0.5],
            isolated: vec![-0.5, -0.25],
            position: 0,
        };
        let mut output = vec![0i16; (playback.len() * 2 + 1) * 2];
        for data in output.chunks_mut(6) {
            playback.fill(data, 2, 32_000);
        }
        assert_eq!(output[..8], [0, 0, 8192, 8192, 16384, 16384, 8192, 8192]);
        let isolated = (2 + GAP) * 4;
        assert!(output[8..isolated - 2].iter().all(|&v| v == 0));
        assert_eq!(
            output[isolated..],
            [-16384, -16384, -12288, -12288, -8192, -8192, -4096, -4096, 0, 0]
        );
        assert!(!playback.fill(&mut [0.0_f32; 2], 2, 32_000));
    }
}
