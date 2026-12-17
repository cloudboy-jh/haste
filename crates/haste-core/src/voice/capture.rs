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

const CHUNK: usize = TARGET_SAMPLE_RATE as usize * 80 / 1000;
const PACKETS: usize = 128;
const PACKET_SAMPLES: usize = 2048;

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
        let device = super::input::open_target(preferred, avoid_bluetooth)?;
        // CPAL's WASAPI input path uses AUDCLNT_SHAREMODE_SHARED. Use the
        // endpoint's mix format and default buffer, not a communications
        // session, exclusive mode, playback stream or a system volume change.
        let default = device
            .default_input_config()
            .map_err(|e| Error::new(format!("could not query microphone format: {e}")))?;
        let format = default.sample_format();
        let config: cpal::StreamConfig = default.into();
        self.record(
            samples,
            config.sample_rate,
            config.channels as usize,
            format,
            |mut input, mut errors| {
                let on_error = move |e| errors.report(e);
                let timeout = Some(START_TIMEOUT);
                let stream = match format {
                    SampleFormat::F32 => device.build_input_stream(
                        config,
                        move |data: &[f32], _| input.push(data, f32::to_bits),
                        on_error,
                        timeout,
                    ),
                    SampleFormat::I16 => device.build_input_stream(
                        config,
                        move |data: &[i16], _| input.push(data, |v| v as u32),
                        on_error,
                        timeout,
                    ),
                    SampleFormat::U16 => device.build_input_stream(
                        config,
                        move |data: &[u16], _| input.push(data, u32::from),
                        on_error,
                        timeout,
                    ),
                    other => {
                        return Err(Error::new(format!(
                            "unsupported microphone sample format: {other:?}"
                        )))
                    }
                }
                .map_err(|e| {
                    Error::with_fix(
                        format!("could not open microphone stream: {e}"),
                        "check OS microphone permissions",
                    )
                })?;
                stream
                    .play()
                    .map_err(|e| Error::new(format!("could not start microphone capture: {e}")))?;
                Ok(stream)
            },
        )
    }

    fn record<S>(
        self,
        samples: &Samples,
        rate: u32,
        channels: usize,
        format: SampleFormat,
        open: impl FnOnce(Input, StreamErrors) -> Result<S>,
    ) -> Result<usize> {
        if self.cancel.is_cancelled() {
            return Ok(0);
        }
        if rate == 0 || !(1..=PACKET_SAMPLES).contains(&channels) {
            return Err(Error::new("invalid microphone format"));
        }
        let (input, errors, mut audio) = Audio::new(rate, channels, format, samples);
        let stream = open(input, errors)?;
        // Starting a stream doesn't mean the headset is delivering audio yet.
        // ActiveCapture cancels this wait on startup timeout or abandoned holds.
        while audio.queue.packets[0].len.load(Ordering::Acquire) == 0 {
            audio.check_errors()?;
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
            match self.stop.recv_timeout(Duration::from_millis(5)) {
                Err(std_mpsc::RecvTimeoutError::Timeout) => audio.drain(&self.updates)?,
                _ => break,
            }
        }
        // Drop joins the WASAPI callback. Only then is the packet queue closed.
        drop(stream);
        if self.cancel.is_cancelled() {
            return Ok(0);
        }
        audio.drain(&self.updates)?;
        audio.resampler.finish()?;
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

struct Audio<'a> {
    queue: Arc<Queue>,
    cursor: usize,
    generation: usize,
    fatal: oneshot::Receiver<cpal::Error>,
    format: SampleFormat,
    channels: usize,
    mono: Vec<f32>,
    level: f32,
    last_level: Instant,
    resampler: Resampler<'a>,
}

impl<'a> Audio<'a> {
    fn new(
        rate: u32,
        channels: usize,
        format: SampleFormat,
        samples: &'a Samples,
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
            resampler: Resampler::new(rate, samples),
        };
        (input, reporter, audio)
    }

    fn check_errors(&mut self) -> Result<()> {
        if let Ok(error) = self.fatal.try_recv() {
            return Err(Error::new(format!("microphone stream failed: {error}")));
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

    fn drain(&mut self, updates: &mpsc::UnboundedSender<VoiceUpdate>) -> Result<()> {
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
                self.resampler.end_segment()?;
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
                                SampleFormat::F32 => f32::from_bits(word),
                                SampleFormat::I16 => word as i16 as f32 / 32768.0,
                                SampleFormat::U16 => (word as f32 - 32768.0) / 32768.0,
                                _ => unreachable!(),
                            }
                        })
                        .sum::<f32>()
                        * scale
                }));
            slot.len.store(0, Ordering::Release);
            self.cursor = (self.cursor + 1) % PACKETS;

            let level = (compute_rms(&self.mono) * 6.5).clamp(0.0, 1.0);
            self.level = self.level * 0.55 + level * 0.45;
            if self.last_level.elapsed() >= Duration::from_millis(33) {
                self.last_level = Instant::now();
                let _ = updates.send(VoiceUpdate::Level(self.level));
            }
            self.resampler.push(&self.mono)?;
        }
        Ok(())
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
