//! Optional feedback on the default shared output. Nothing here opens an input,
//! selects a communications device, or changes a session or endpoint volume.

mod signal;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::{Deserialize, Serialize};
use signal::Voice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Listen,
    Release,
    Accepted,
    Complete,
    Approval,
    Error,
    Inserted,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SoundSettings {
    pub profile: String,
    pub volume: u8,
    pub enabled: bool,
    pub listening: bool,
    pub completion: bool,
    pub alerts: bool,
    pub suppress_meetings: bool,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            profile: "minimal".into(),
            volume: 25,
            enabled: true,
            listening: true,
            completion: true,
            alerts: true,
            suppress_meetings: true,
        }
    }
}

impl SoundSettings {
    // None ignores this event. Zero fades any pending/current sound without
    // starting a new one, including cancellation in the minimal profile.
    fn level(&self, cue: Cue) -> Option<u8> {
        if !self.enabled
            || self.volume == 0
            || !matches!(self.profile.as_str(), "minimal" | "standard")
        {
            return Some(0);
        }
        let standard = self.profile == "standard";
        match cue {
            Cue::Listen | Cue::Release if !self.listening => None,
            Cue::Approval | Cue::Error if !self.alerts => None,
            Cue::Accepted if !standard || !self.completion => None,
            Cue::Inserted | Cue::Complete if !self.completion => None,
            Cue::Cancelled if !standard || !self.completion => Some(0),
            _ => Some(self.volume.min(100)),
        }
    }
}

const FRESH: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(800);

#[derive(Clone, Copy)]
struct Request {
    cue: Cue,
    level: u8,
    suppress_meetings: bool,
    at: Instant,
}

impl Request {
    fn allowed(&self, meeting: impl FnOnce() -> Option<bool>) -> bool {
        !self.suppress_meetings || meeting() == Some(false)
    }

    fn redundant(&self, previous: Option<(Cue, Instant)>) -> bool {
        let Some((last, at)) = previous else {
            return false;
        };
        let gap = self.at.saturating_duration_since(at);
        if self.cue == last {
            return gap < Duration::from_millis(400);
        }
        // A fast dispatch often reports acceptance immediately after release.
        // Don't turn that into two ticks, or bury a more important notification.
        match self.cue {
            Cue::Accepted => gap < Duration::from_millis(180),
            Cue::Approval | Cue::Error | Cue::Cancelled => false,
            _ => gap < Duration::from_millis(80) && last != Cue::Listen,
        }
    }
}

static START: Once = Once::new();
static NEXT: Mutex<Option<Request>> = Mutex::new(None);
static READY: Condvar = Condvar::new();

/// Publish only the latest event. Device setup and meeting detection never run
/// on the caller, and neither holds the inbox lock.
pub fn play(cue: Cue, settings: &crate::storage::Settings) {
    let sound = &settings.sound;
    let Some(level) = sound.level(cue) else {
        return;
    };
    if level == 0 && !START.is_completed() {
        return;
    }
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("haste-sound".into())
            .spawn(worker);
    });
    *NEXT.lock().unwrap() = Some(Request {
        cue,
        level,
        suppress_meetings: sound.suppress_meetings,
        at: Instant::now(),
    });
    READY.notify_one();
}

fn worker() {
    let mut output: Option<Output> = None;
    let mut previous = None;
    loop {
        let mut inbox = NEXT.lock().unwrap();
        if output.is_some() {
            (inbox, _) = READY
                .wait_timeout_while(inbox, IDLE, |q| q.is_none())
                .unwrap();
        } else {
            inbox = READY.wait_while(inbox, |q| q.is_none()).unwrap();
        }
        let next = inbox.take();
        drop(inbox);
        let Some(mut request) = next else {
            // Don't leave an active silent audio session on an idle desktop.
            output = None;
            continue;
        };
        if request.level > 0 && request.redundant(previous) {
            continue;
        }
        if request.level > 0 && !request.allowed(crate::platform::system::meeting_active) {
            request.level = 0;
        }
        if output
            .as_ref()
            .is_some_and(|out| out.slot.failed.load(Ordering::Relaxed))
        {
            output = None;
        }
        if request.level > 0 && output.is_none() && request.at.elapsed() < FRESH {
            output = Output::open();
        }
        let Some(out) = &output else { continue };
        // A probe or slow endpoint can outlive the event it was opening for.
        if NEXT.lock().unwrap().is_some() || (request.level > 0 && request.at.elapsed() >= FRESH) {
            continue;
        }
        previous = (request.level > 0).then_some((request.cue, request.at));
        *out.slot.next.lock().unwrap() = Some(request);
    }
}

#[derive(Default)]
struct Slot {
    next: Mutex<Option<Request>>,
    failed: AtomicBool,
}

struct Output {
    _stream: cpal::Stream,
    slot: Arc<Slot>,
}

impl Output {
    fn open() -> Option<Self> {
        let device = cpal::default_host().default_output_device()?;
        // WASAPI shared mode, endpoint mix rate and default buffer size.
        let config = device.default_output_config().ok()?;
        match config.sample_format() {
            SampleFormat::F32 => Self::build::<f32>(device, config.into()),
            SampleFormat::I16 => Self::build::<i16>(device, config.into()),
            SampleFormat::U16 => Self::build::<u16>(device, config.into()),
            SampleFormat::I32 => Self::build::<i32>(device, config.into()),
            _ => None,
        }
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: cpal::Device,
        config: cpal::StreamConfig,
    ) -> Option<Self> {
        let slot = Arc::new(Slot::default());
        let commands = slot.clone();
        let errors = slot.clone();
        let mut voice = Voice::new(config.sample_rate);
        let channels = config.channels as usize;
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    // Never wait for the worker in a real-time callback.
                    let next = commands.next.try_lock().ok().and_then(|mut q| q.take());
                    if let Some(req) = next {
                        if req.level == 0 || req.at.elapsed() < FRESH {
                            voice.interrupt(req.cue, req.level);
                        }
                    }
                    for frame in data.chunks_exact_mut(channels) {
                        frame.fill(T::from_sample(voice.sample()));
                    }
                },
                move |_| errors.failed.store(true, Ordering::Relaxed),
                Some(FRESH),
            )
            .ok()?;
        stream.play().ok()?;
        Some(Self {
            _stream: stream,
            slot,
        })
    }
}

#[cfg(test)]
mod tests;
