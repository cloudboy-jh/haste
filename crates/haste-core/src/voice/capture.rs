//! CPAL only publishes raw packets. The mic thread converts them, independently
//! of the (occasionally much slower) native decoder on the STT thread.

use super::{compute_rms, VoiceUpdate, START_TIMEOUT, TARGET_SAMPLE_RATE};
use crate::error::{Error, Result};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use transcribe_cpp::CancelToken;

mod activity;
pub(super) use activity::SpeechActivity;

const CHUNK: usize = TARGET_SAMPLE_RATE as usize * 80 / 1000;
const PACKETS: usize = 128;
const PACKET_SAMPLES: usize = 2048;
const POLL: Duration = Duration::from_millis(5);
// A USB endpoint may need to wake up. Leave time within the overall capture
// deadline for device resolution, stream teardown and a named startup error.
const FIRST_PACKET: Duration = Duration::from_secs(4);
const STALE: Duration = Duration::from_secs(2);
const PREVIEW: Duration = Duration::from_secs(10);

/// Run a level-only test on the caller's worker. The callback runs there,
/// never on the audio thread. Dropping the stop sender also closes the mic.
pub fn preview_microphone(
    preferred: Option<String>,
    avoid_bluetooth: bool,
    level: impl FnMut(f32) + Send,
    stop: std_mpsc::Receiver<()>,
) -> Result<()> {
    let deadline = Instant::now() + PREVIEW;
    let stopped = || !matches!(stop.try_recv(), Err(std_mpsc::TryRecvError::Empty));
    if stopped() {
        return Ok(());
    }
    let mic = Microphone::resolve(preferred.as_deref(), avoid_bluetooth)?;
    if stopped() || Instant::now() >= deadline {
        return Ok(());
    }
    let (input, errors, mut audio) = Audio::new(mic.config.channels as usize, mic.format);
    let _stream = mic.open(input, errors, &mut audio)?;
    audio.last_packet = Instant::now();
    audio.preview(level, &stop, deadline)
}

struct Microphone {
    device: cpal::Device,
    name: String,
    config: cpal::StreamConfig,
    format: SampleFormat,
}

impl Microphone {
    fn resolve(preferred: Option<&str>, avoid_bluetooth: bool) -> Result<Self> {
        let (device, name) = super::input::open_target(preferred, avoid_bluetooth)?;
        // WASAPI shared mode with the endpoint mix format and default buffer.
        // Don't open a playback stream, communications session or volume control.
        let default = device
            .default_input_config()
            .map_err(|e| mic_error(&format!("could not query microphone “{name}”"), e))?;
        let format = default.sample_format();
        let config: cpal::StreamConfig = default.into();
        if config.sample_rate == 0 || !(1..=PACKET_SAMPLES).contains(&(config.channels as usize)) {
            return Err(Error::with_fix(
                format!("invalid audio format for microphone “{name}”"),
                "choose another microphone in Settings",
            ));
        }
        Ok(Self {
            device,
            name,
            config,
            format,
        })
    }

    fn open(
        self,
        mut input: Input,
        mut errors: StreamErrors,
        audio: &mut Audio,
    ) -> Result<cpal::Stream> {
        let on_error = move |e| errors.report(e);
        macro_rules! stream {
            ($sample:ty, $bits:expr) => {
                self.device.build_input_stream(
                    self.config,
                    move |data: &[$sample], _| input.push(data, $bits),
                    on_error,
                    Some(START_TIMEOUT),
                )
            };
        }
        let stream = match self.format {
            SampleFormat::F32 => stream!(f32, f32::to_bits),
            SampleFormat::I16 => stream!(i16, |v| v as u32),
            SampleFormat::U16 => stream!(u16, u32::from),
            SampleFormat::I32 => stream!(i32, |v| v as u32),
            SampleFormat::U8 => stream!(u8, u32::from),
            other => {
                return Err(Error::with_fix(
                    format!(
                        "unsupported microphone format on “{}”: {other:?}",
                        self.name
                    ),
                    "select a microphone with a standard PCM format in Settings",
                ))
            }
        }
        .map_err(|e| mic_error(&format!("could not open microphone “{}”", self.name), e))?;
        stream
            .play()
            .map_err(|e| mic_error(&format!("could not start microphone “{}”", self.name), e))?;
        audio.name = self.name;
        Ok(stream)
    }
}

fn mic_error(action: &str, error: cpal::Error) -> Error {
    #[cfg(target_os = "macos")]
    let permission = "allow microphone access in System Settings → Privacy & Security → Microphone";
    #[cfg(not(target_os = "macos"))]
    let permission =
        "allow microphone access for desktop apps in Windows Settings → Privacy & security → Microphone";
    let fix = match error.kind() {
        ErrorKind::PermissionDenied => permission,
        ErrorKind::DeviceBusy => {
            "wait for exclusive microphone use to end or choose another microphone in Settings"
        }
        ErrorKind::DeviceChanged | ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
            "reconnect the microphone or select another input in Settings, then try again"
        }
        _ => "check microphone permissions and test the selected input in Settings",
    };
    Error::with_fix(format!("{action}: {error}"), fix)
}

pub(super) type Samples = std_mpsc::SyncSender<Vec<f32>>;

pub(super) struct Recorder {
    pub ready: oneshot::Sender<()>,
    pub stop: std_mpsc::Receiver<()>,
    pub cancel: CancelToken,
    pub updates: mpsc::UnboundedSender<VoiceUpdate>,
}

impl Recorder {
    pub(super) fn feed(
        self,
        source: impl FnOnce(Self, &Samples) -> Result<()> + Send + 'static,
        mut feed: impl FnMut(&[f32]) -> Result<()>,
    ) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Ok(());
        }
        // Bound decoder lag without ever blocking the mic behind inference.
        let (tx, rx) = std_mpsc::sync_channel(256);
        let cancel = self.cancel.clone();
        let mic_cancel = cancel.clone();
        let mic = thread::Builder::new()
            .name("haste-mic".into())
            .spawn(move || {
                let result = source(self, &tx);
                if result.is_err() {
                    mic_cancel.cancel();
                }
                result
            })
            .map_err(|e| Error::new(format!("could not spawn mic thread: {e}")))?;

        let mut result = Ok(());
        for chunk in &rx {
            if cancel.is_cancelled() {
                break;
            }
            if let Err(e) = feed(&chunk) {
                // Native cancellation can interrupt a feed already in progress.
                if !cancel.is_cancelled() {
                    result = Err(e);
                    cancel.cancel();
                }
                break;
            }
        }
        // EOF follows stream shutdown and the last partial chunk. Never finalize
        // a truncated command when the mic failed or its thread panicked.
        mic.join()
            .map_err(|_| Error::new("microphone thread exited unexpectedly"))??;
        result
    }

    pub(super) fn microphone(
        self,
        preferred: Option<&str>,
        avoid_bluetooth: bool,
        samples: &Samples,
    ) -> Result<usize> {
        let mic = Microphone::resolve(preferred, avoid_bluetooth)?;
        self.record(
            samples,
            mic.config.sample_rate,
            mic.config.channels as usize,
            mic.format,
            |input, errors, audio| mic.open(input, errors, audio),
        )
    }

    fn record<S>(
        self,
        samples: &Samples,
        rate: u32,
        channels: usize,
        format: SampleFormat,
        open: impl FnOnce(Input, StreamErrors, &mut Audio) -> Result<S>,
    ) -> Result<usize> {
        if self.cancel.is_cancelled() {
            return Ok(0);
        }
        let (input, errors, mut audio) = Audio::new(channels, format);
        let mut resampler = Resampler::new(rate, samples);
        let level = |value| {
            let _ = self.updates.send(VoiceUpdate::Level(value));
        };
        let stream = open(input, errors, &mut audio)?;
        audio.last_packet = Instant::now();
        // Starting a stream doesn't mean the headset is delivering audio yet.
        // ActiveCapture cancels this wait on startup timeout or abandoned holds.
        while audio.queue.packets[0].len.load(Ordering::Acquire) == 0 {
            audio.check_errors()?;
            audio.check_fresh()?;
            if self.cancel.is_cancelled() {
                return Ok(0);
            }
            thread::sleep(Duration::from_millis(2));
        }
        audio.check_errors()?;
        if self.ready.send(()).is_err() {
            return Ok(0);
        }
        while !self.cancel.is_cancelled() {
            match self.stop.recv_timeout(POLL) {
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    audio.drain(Some(&mut resampler), level)?;
                }
                _ => break,
            }
        }
        // Drop joins the WASAPI callback. Only then is the packet queue closed.
        drop(stream);
        if self.cancel.is_cancelled() {
            return Ok(0);
        }
        audio.drain(Some(&mut resampler), level)?;
        resampler.finish()?;
        let gaps = audio.queue.gaps.load(Ordering::Relaxed);
        let denied = audio.queue.realtime_denied.load(Ordering::Relaxed);
        if gaps != 0 || denied {
            eprintln!(
                "haste mic: {gaps} stream discontinuities, realtime scheduling denied: {denied}"
            );
        }
        Ok(audio.queue.xruns.load(Ordering::Relaxed))
    }
}

// Single producer and single consumer, each with its own cursor. A nonzero
// length publishes a whole packet; clearing it releases the slot for reuse.
// Relaxed atomic sample words keep the handoff safe without unsafe aliasing,
// channel wakeups, allocation, or locks on the audio thread.
struct Packet {
    len: AtomicUsize,
    generation: AtomicUsize,
    data: [AtomicU32; PACKET_SAMPLES],
}

struct Queue {
    packets: Box<[Packet]>,
    dropped: AtomicUsize,
    gaps: AtomicUsize,
    xruns: AtomicUsize,
    realtime_denied: AtomicBool,
}

struct Input {
    queue: Arc<Queue>,
    cursor: usize,
    packet_len: usize,
}

impl Input {
    fn push<T: Copy>(&mut self, data: &[T], bits: impl Fn(T) -> u32) {
        let generation = self.queue.gaps.load(Ordering::Relaxed);
        for (index, part) in data.chunks(self.packet_len).enumerate() {
            let slot = &self.queue.packets[self.cursor];
            if slot.len.load(Ordering::Acquire) != 0 {
                self.queue
                    .dropped
                    .fetch_add(data.len() - index * self.packet_len, Ordering::Relaxed);
                return;
            }
            for (dest, &value) in slot.data.iter().zip(part) {
                dest.store(bits(value), Ordering::Relaxed);
            }
            slot.generation.store(generation, Ordering::Relaxed);
            slot.len.store(part.len(), Ordering::Release);
            self.cursor = (self.cursor + 1) % PACKETS;
        }
    }
}

struct StreamErrors {
    queue: Arc<Queue>,
    fatal: Option<oneshot::Sender<cpal::Error>>,
}

impl StreamErrors {
    fn report(&mut self, error: cpal::Error) {
        match error.kind() {
            ErrorKind::Xrun => {
                self.queue.gaps.fetch_add(1, Ordering::Relaxed);
                self.queue.xruns.fetch_add(1, Ordering::Relaxed);
            }
            ErrorKind::RealtimeDenied => self.queue.realtime_denied.store(true, Ordering::Relaxed),
            _ => {
                // DeviceChanged is terminal: never splice in a different mic.
                // Move the first error, including backend details, without formatting it here.
                if let Some(tx) = self.fatal.take() {
                    let _ = tx.send(error);
                }
            }
        }
    }
}

struct Audio {
    queue: Arc<Queue>,
    cursor: usize,
    generation: usize,
    fatal: oneshot::Receiver<cpal::Error>,
    format: SampleFormat,
    channels: usize,
    mono: Vec<f32>,
    level: f32,
    last_level: Instant,
    last_packet: Instant,
    name: String,
    received: bool,
}

impl Audio {
    fn new(channels: usize, format: SampleFormat) -> (Input, StreamErrors, Self) {
        let queue = Arc::new(Queue {
            packets: (0..PACKETS)
                .map(|_| Packet {
                    len: AtomicUsize::new(0),
                    generation: AtomicUsize::new(0),
                    data: [const { AtomicU32::new(0) }; PACKET_SAMPLES],
                })
                .collect(),
            dropped: AtomicUsize::new(0),
            gaps: AtomicUsize::new(0),
            xruns: AtomicUsize::new(0),
            realtime_denied: AtomicBool::new(false),
        });
        let (fatal, errors) = oneshot::channel();
        let frames = PACKET_SAMPLES / channels;
        let input = Input {
            queue: queue.clone(),
            cursor: 0,
            packet_len: frames * channels,
        };
        let reporter = StreamErrors {
            queue: queue.clone(),
            fatal: Some(fatal),
        };
        let audio = Self {
            queue,
            cursor: 0,
            generation: 0,
            fatal: errors,
            format,
            channels,
            mono: Vec::with_capacity(frames),
            level: 0.0,
            last_level: Instant::now(),
            last_packet: Instant::now(),
            name: String::new(),
            received: false,
        };
        (input, reporter, audio)
    }

    fn preview(
        &mut self,
        mut level: impl FnMut(f32),
        stop: &std_mpsc::Receiver<()>,
        deadline: Instant,
    ) -> Result<()> {
        while matches!(
            stop.recv_timeout(POLL),
            Err(std_mpsc::RecvTimeoutError::Timeout)
        ) && Instant::now() < deadline
        {
            self.drain(None, &mut level)?;
        }
        Ok(())
    }

    // A stalled driver may not post a CPAL error. Silence is still a stream
    // of packets, so use arrival time, not RMS, to reject a truncated hold.
    fn check_fresh(&self) -> Result<()> {
        let elapsed = self.last_packet.elapsed();
        if !self.received && elapsed >= FIRST_PACKET {
            return Err(Error::with_fix(
                format!("Microphone “{}” opened but sent no audio", self.name),
                "check the device's privacy switch or select another input in Settings → Dictation",
            ));
        }
        if self.received && elapsed >= STALE {
            return Err(Error::with_fix(
                format!("Microphone “{}” stopped delivering audio", self.name),
                "reconnect it or select another input in Settings, then try again",
            ));
        }
        Ok(())
    }

    fn check_errors(&mut self) -> Result<()> {
        if let Ok(error) = self.fatal.try_recv() {
            return Err(mic_error("microphone stream failed", error));
        }
        let dropped = self.queue.dropped.load(Ordering::Relaxed);
        if dropped != 0 {
            let frames = dropped / self.channels;
            return Err(Error::new(format!(
                "microphone overloaded: lost {frames} audio frames; please repeat"
            )));
        }
        Ok(())
    }

    fn drain(
        &mut self,
        mut resampler: Option<&mut Resampler<'_>>,
        mut on_level: impl FnMut(f32),
    ) -> Result<()> {
        self.check_errors()?;
        for _ in 0..PACKETS {
            let slot = &self.queue.packets[self.cursor];
            let len = slot.len.load(Ordering::Acquire);
            if len == 0 {
                break;
            }
            let generation = slot.generation.load(Ordering::Relaxed);
            if generation != self.generation {
                // WASAPI reports a discontinuity just before its next packet.
                // Don't interpolate across a gap or reset older, queued packets.
                if let Some(resampler) = &mut resampler {
                    resampler.end_segment()?;
                }
                self.level = 0.0;
                self.generation = generation;
            }
            let data = &slot.data[..len];
            self.mono.clear();
            let scale = 1.0 / self.channels as f32;
            self.mono
                .extend(data.chunks_exact(self.channels).map(|frame| {
                    frame
                        .iter()
                        .map(|sample| {
                            let word = sample.load(Ordering::Relaxed);
                            match self.format {
                                SampleFormat::F32 => f32::from_bits(word).clamp(-1.0, 1.0),
                                SampleFormat::I16 => word as i16 as f32 / 32768.0,
                                SampleFormat::U16 => (word as f32 - 32768.0) / 32768.0,
                                SampleFormat::I32 => word as i32 as f32 / 2147483648.0,
                                SampleFormat::U8 => (word as f32 - 128.0) / 128.0,
                                _ => unreachable!(),
                            }
                        })
                        .sum::<f32>()
                        * scale
                }));
            slot.len.store(0, Ordering::Release);
            self.cursor = (self.cursor + 1) % PACKETS;

            self.last_packet = Instant::now();
            self.received = true;
            let rms = compute_rms(&self.mono);
            if !rms.is_finite() {
                return Err(Error::with_fix(
                    "Microphone returned invalid audio samples",
                    "reconnect it or select another input in Settings",
                ));
            }
            let level = (rms * 6.5).clamp(0.0, 1.0);
            self.level = self.level * 0.55 + level * 0.45;
            if self.last_packet.duration_since(self.last_level) >= Duration::from_millis(33) {
                self.last_level = self.last_packet;
                on_level(self.level);
            }
            if let Some(resampler) = &mut resampler {
                resampler.push(&self.mono)?;
            }
        }
        self.check_fresh()
    }
}

struct Resampler<'a> {
    rate: u32,
    phase: u32,
    previous: Option<f32>,
    chunk: Vec<f32>,
    samples: &'a Samples,
}

impl<'a> Resampler<'a> {
    fn new(rate: u32, samples: &'a Samples) -> Self {
        Self {
            rate,
            phase: 0,
            previous: None,
            chunk: Vec::with_capacity(CHUNK),
            samples,
        }
    }

    // Position of the next output in units of 1 / TARGET_SAMPLE_RATE input
    // frames. Integer phase makes the result independent of packet boundaries.
    fn push(&mut self, mono: &[f32]) -> Result<()> {
        for &value in mono {
            if let Some(previous) = self.previous {
                while self.phase <= TARGET_SAMPLE_RATE {
                    if self.phase == TARGET_SAMPLE_RATE {
                        self.emit(value)?;
                    } else {
                        let fraction = self.phase as f32 / TARGET_SAMPLE_RATE as f32;
                        self.emit(previous + (value - previous) * fraction)?;
                    }
                    self.phase += self.rate;
                }
                self.phase -= TARGET_SAMPLE_RATE;
            } else {
                self.emit(value)?;
                self.phase = self.rate;
            }
            self.previous = Some(value);
        }
        Ok(())
    }

    fn emit(&mut self, value: f32) -> Result<()> {
        self.chunk.push(value);
        if self.chunk.len() == CHUNK {
            self.send()?;
            self.chunk = Vec::with_capacity(CHUNK);
        }
        Ok(())
    }

    fn send(&mut self) -> Result<()> {
        self.samples
            .try_send(std::mem::take(&mut self.chunk))
            .map_err(|e| match e {
                std_mpsc::TrySendError::Full(_) => {
                    Error::new("speech recognition fell behind; please repeat")
                }
                std_mpsc::TrySendError::Disconnected(_) => {
                    Error::new("speech recognition worker stopped")
                }
            })
    }

    fn end_segment(&mut self) -> Result<()> {
        if let Some(last) = self.previous.take() {
            while self.phase < TARGET_SAMPLE_RATE {
                self.emit(last)?;
                self.phase += self.rate;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        self.end_segment()?;
        if !self.chunk.is_empty() {
            self.send()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
