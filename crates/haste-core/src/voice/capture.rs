//! CPAL only publishes raw packets. The mic thread converts them independently
//! of both native workers: optional isolation and speech recognition.

use super::{isolation, CaptureMarks, VoiceLevel, VoiceUpdate, START_TIMEOUT, TARGET_SAMPLE_RATE};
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
mod preview;
pub use preview::preview_microphone;
mod spectrum;
pub(super) use activity::SpeechActivity;

const CHUNK: usize = isolation::BLOCK;
// Bound native worker lag in 16 kHz blocks, independent of the device's
// callback size, channel count and sample rate.
const BUFFERED_CHUNKS: usize = 256;
const PACKETS: usize = 128;
const PACKET_SAMPLES: usize = 2048;
const POLL: Duration = Duration::from_millis(5);
// A USB endpoint may need to wake up. Leave time within the overall capture
// deadline for device resolution, stream teardown and a named startup error.
const FIRST_PACKET: Duration = Duration::from_secs(4);
const STALE: Duration = Duration::from_secs(2);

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
        let marks = input.marks.clone();
        let mut retries = 0;
        let stream = loop {
            if marks
                .as_deref()
                .is_some_and(CaptureMarks::ended_before_audio)
            {
                return Err(Error::new(format!(
                    "Recording ended before microphone “{}” could start",
                    self.name
                )));
            }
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
            let built = match self.format {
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
            };
            let error = match built {
                Ok(stream) => break stream,
                Err(error) => error,
            };
            let Some(delay) = open_retry(error.kind(), &mut retries) else {
                return Err(mic_error(
                    &format!("could not open microphone “{}”", self.name),
                    error,
                ));
            };
            thread::sleep(delay);
            // Never reuse packets or an error channel from a failed stream.
            (input, errors, *audio) = Audio::new(
                audio.channels,
                audio.format,
                audio.spectrum.as_ref().map(|_| self.config.sample_rate),
            );
            if let Some(marks) = &marks {
                marks.retries.store(retries, Ordering::Relaxed);
                input.marks = Some(marks.clone());
            }
        };
        stream
            .play()
            .map_err(|e| mic_error(&format!("could not start microphone “{}”", self.name), e))?;
        audio.name = self.name;
        Ok(stream)
    }
}

fn open_retry(kind: ErrorKind, retries: &mut u8) -> Option<Duration> {
    match kind {
        ErrorKind::DeviceBusy => crate::error::retry_delay(retries),
        _ => None,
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
            return Error::with_fix(
                "Microphone busy",
                "Close the app using your microphone or choose another input in Settings.",
            )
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
    pub isolate: bool,
    pub marks: Option<Arc<CaptureMarks>>,
    pub ready: oneshot::Sender<()>,
    pub stop: std_mpsc::Receiver<()>,
    pub cancel: CancelToken,
    pub updates: mpsc::UnboundedSender<VoiceUpdate>,
}

impl Recorder {
    pub(super) fn start(
        self,
        source: impl FnOnce(Self, &Samples) -> Result<()> + Send + 'static,
    ) -> Result<Recording> {
        // Bound decoder lag without ever blocking the mic behind inference.
        let (tx, rx) = std_mpsc::sync_channel(BUFFERED_CHUNKS);
        let cancel = self.cancel.clone();
        let mic_cancel = cancel.clone();
        let mic = thread::Builder::new()
            .name("haste-mic".into())
            .spawn(move || {
                if mic_cancel.is_cancelled() {
                    return Ok(());
                }
                let result = source(self, &tx);
                if result.is_err() {
                    mic_cancel.cancel();
                }
                result
            })
            .map_err(|e| Error::new(format!("could not spawn mic thread: {e}")))?;

        Ok(Recording {
            mic: Some(mic),
            cancel,
            rx,
        })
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
        let (mut input, errors, mut audio) =
            Audio::new(channels, format, (!self.isolate).then_some(rate));
        input.marks = self.marks.clone();
        let stream = open(input, errors, &mut audio)?;
        audio.last_packet = Instant::now();
        // A late first callback must not turn speech after release into a command.
        loop {
            audio.check_errors()?;
            if self.cancel.is_cancelled() {
                return Ok(0);
            }
            let received = audio.queue.packets[0].len.load(Ordering::Acquire) != 0;
            if self
                .marks
                .as_deref()
                .is_some_and(CaptureMarks::ended_before_audio)
            {
                return Err(audio.no_audio());
            }
            if received {
                break;
            }
            audio.check_fresh()?;
            thread::sleep(Duration::from_millis(2));
        }
        if self.cancel.is_cancelled() || self.ready.send(()).is_err() {
            return Ok(0);
        }
        let capture = |target: &Samples| {
            let mut resampler = Resampler::new(rate, target);
            let level = |value| {
                let _ = self.updates.send(VoiceUpdate::Level(value));
            };
            while !self.cancel.is_cancelled() {
                // The first packet is already queued; don't defer it a poll period.
                audio.drain(Some(&mut resampler), level)?;
                if !matches!(
                    self.stop.recv_timeout(POLL),
                    Err(std_mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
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
        };
        if !self.isolate {
            return capture(samples);
        }
        with_isolation(&self.cancel, capture, |blocks, cancel| {
            isolate(
                blocks,
                samples,
                &self.updates,
                cancel,
                self.marks.as_deref(),
            )
        })
    }
}

pub(super) struct Recording {
    mic: Option<thread::JoinHandle<Result<()>>>,
    cancel: CancelToken,
    rx: std_mpsc::Receiver<Vec<f32>>,
}

impl Recording {
    fn chunks(&self) -> impl Iterator<Item = Vec<f32>> + '_ {
        self.rx.iter().take_while(|_| !self.cancel.is_cancelled())
    }

    // The stream still needs every sample used for the one-shot preview.
    // Reuse the first buffer and stop at the first complete block past `min`.
    pub(super) fn prefix(&self, min: usize) -> Vec<f32> {
        let mut chunks = self.chunks();
        let Some(mut pcm) = chunks.next() else {
            return Vec::new();
        };
        if pcm.len() < min {
            pcm.reserve(min + CHUNK - pcm.len());
            for chunk in chunks {
                pcm.extend_from_slice(&chunk);
                if pcm.len() >= min {
                    break;
                }
            }
        }
        pcm
    }

    pub(super) fn feed(self, mut feed: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
        let mut result = Ok(());
        for chunk in self.chunks() {
            if let Err(e) = feed(&chunk) {
                // Native cancellation can interrupt a feed already in progress.
                if !self.cancel.is_cancelled() {
                    result = Err(e);
                    self.cancel.cancel();
                }
                break;
            }
        }
        // EOF follows stream shutdown and the last partial chunk. Never finalize
        // a truncated command when the mic failed or its thread panicked.
        self.join()?;
        result
    }

    pub(super) fn join(mut self) -> Result<()> {
        self.mic
            .take()
            .unwrap()
            .join()
            .map_err(|_| Error::new("microphone thread exited unexpectedly"))?
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        // Decoder initialization may fail while the microphone is starting.
        if let Some(mic) = self.mic.take() {
            self.cancel.cancel();
            let _ = mic.join();
        }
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
    marks: Option<Arc<CaptureMarks>>,
    cursor: usize,
    packet_len: usize,
}

impl Input {
    fn push<T: Copy>(&mut self, data: &[T], bits: impl Fn(T) -> u32) {
        // The callback can run before open returns. Silence counts; an empty
        // callback does not. Only the producer writes the first packet mark.
        if !data.is_empty() {
            if let Some(marks) = self.marks.take() {
                let _ = marks.first_audio.set(Instant::now());
            }
        }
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
    spectrum: Option<spectrum::Spectrum>,
    last_packet: Instant,
    name: String,
    received: bool,
}

impl Audio {
    fn new(
        channels: usize,
        format: SampleFormat,
        meter_rate: Option<u32>,
    ) -> (Input, StreamErrors, Self) {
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
            marks: None,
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
            spectrum: meter_rate.map(spectrum::Spectrum::new),
            last_packet: Instant::now(),
            name: String::new(),
            received: false,
        };
        (input, reporter, audio)
    }

    fn preview(
        &mut self,
        mut level: impl FnMut(VoiceLevel),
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

    fn no_audio(&self) -> Error {
        Error::with_fix(
            format!("Microphone “{}” opened but sent no audio", self.name),
            "check the device's privacy switch or select another input in Settings → Voice",
        )
    }

    // A stalled driver may not post a CPAL error. Silence is still a stream
    // of packets, so use arrival time, not RMS, to reject a truncated hold.
    fn check_fresh(&self) -> Result<()> {
        let elapsed = self.last_packet.elapsed();
        if !self.received && elapsed >= FIRST_PACKET {
            return Err(self.no_audio());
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
        mut on_level: impl FnMut(VoiceLevel),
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
                if let Some(meter) = &mut self.spectrum {
                    meter.reset();
                }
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
            if self.mono.iter().any(|sample| !sample.is_finite()) {
                return Err(Error::with_fix(
                    "Microphone returned invalid audio samples",
                    "reconnect it or select another input in Settings",
                ));
            }
            if let Some(meter) = &mut self.spectrum {
                meter.push(&self.mono, &mut on_level);
            }
            if let Some(resampler) = &mut resampler {
                resampler.push(&self.mono)?;
            }
        }
        self.check_fresh()
    }
}

// Loading and priming a cold isolator can outlast the entire callback ring.
// Drain it on the mic thread even then, and close the device on release before
// waiting for isolation to catch up. Only clean PCM goes to the meter and STT.
fn with_isolation(
    cancel: &CancelToken,
    capture: impl FnOnce(&Samples) -> Result<usize>,
    filter: impl FnOnce(&std_mpsc::Receiver<Vec<f32>>, &CancelToken) -> Result<()> + Send,
) -> Result<usize> {
    thread::scope(|scope| {
        let (tx, rx) = std_mpsc::sync_channel(BUFFERED_CHUNKS);
        let worker_cancel = cancel.clone();
        let worker = thread::Builder::new()
            .name("haste-isolation".into())
            .spawn_scoped(scope, move || {
                let result = filter(&rx, &worker_cancel);
                if result.is_err() {
                    worker_cancel.cancel();
                }
                result
            })
            .map_err(|e| Error::new(format!("could not spawn isolation thread: {e}")))?;
        let result = capture(&tx);
        if result.is_err() {
            cancel.cancel();
        }
        drop(tx);
        // Prefer the worker's actual error to a disconnected channel.
        worker
            .join()
            .map_err(|_| Error::new("voice isolation thread exited unexpectedly"))??;
        result
    })
}

fn isolate(
    blocks: &std_mpsc::Receiver<Vec<f32>>,
    samples: &Samples,
    updates: &mpsc::UnboundedSender<VoiceUpdate>,
    cancel: &CancelToken,
    marks: Option<&CaptureMarks>,
) -> Result<()> {
    if cancel.is_cancelled() {
        return Ok(());
    }
    let mut stream = isolation::Stream::new(marks)?;
    let mut meter = spectrum::Spectrum::new(TARGET_SAMPLE_RATE);
    let mut emit = |_, pcm: &[f32]| send_samples(samples, pcm.to_vec());
    for block in blocks {
        if cancel.is_cancelled() {
            return Ok(());
        }
        if block.len() < CHUNK {
            return stream.finish(&block, &mut emit);
        }
        stream.push(&block, &mut emit, |pcm| {
            meter.push(pcm, |v| {
                let _ = updates.send(VoiceUpdate::Level(v));
            });
        })?;
    }
    if !cancel.is_cancelled() {
        stream.finish(&[], &mut emit)?;
    }
    Ok(())
}

fn send_samples(samples: &Samples, pcm: Vec<f32>) -> Result<()> {
    samples.try_send(pcm).map_err(|e| match e {
        std_mpsc::TrySendError::Full(_) => {
            Error::new("speech recognition fell behind; please repeat")
        }
        std_mpsc::TrySendError::Disconnected(_) => Error::new("speech recognition worker stopped"),
    })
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
            send_samples(self.samples, std::mem::take(&mut self.chunk))?;
            self.chunk = Vec::with_capacity(CHUNK);
        }
        Ok(())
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
            send_samples(self.samples, self.chunk)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
