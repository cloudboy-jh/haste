//! Haste Voice: on-device speech recognition powered by NVIDIA Parakeet.
//!
//! - Captures microphone audio directly via `cpal`, resamples to 16 kHz mono
//!   `f32`, and uses the same isolated signal for recognition and the live pill.
//! - Streams chunks into `transcribe-cpp`'s Parakeet Unified English model so
//!   live partial words appear on the pill while you speak, and the final
//!   transcript is ready the moment you release the hotkey.
//! - Reuses a verified local model in place. Downloads require an explicit request.

mod capture;
mod compute;
mod input;
mod isolation;
mod model;

pub use capture::preview_microphone;
pub use model::{
    ensure_model_downloaded, locate_model, model_file_ready, model_status, refresh_model_status,
    use_automatic_model,
};

use crate::error::{Error, Result};
use crate::storage::models_dir;
use capture::{Recorder, Samples};
use futures_util::future::BoxFuture;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{mpsc as std_mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use transcribe_cpp::CancelToken;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
pub const ENGINE_NAME: &str = "Haste Voice";
pub const ENGINE_VERSION: &str = "1.0.0";
pub const MODEL_ID: &str = "parakeet-unified-en";
pub const MODEL_DISPLAY_NAME: &str = "NVIDIA Parakeet Unified English (0.6B Q8_0)";
pub const MODEL_FILENAME: &str = "parakeet-unified-en-0.6b-Q8_0.gguf";
pub const MODEL_DOWNLOAD_URL: &str = "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/7e948f21b7bdbac698d3318db9d350f1096f3b6c/parakeet-unified-en-0.6b-Q8_0.gguf";

/// Final result of a dictation utterance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOutcome {
    Transcript(String),
    NoSpeech,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicrophoneMode {
    Level,
    Compare,
}

pub const VOICE_BANDS: usize = 27;

/// Local display levels, low to high frequency. No samples or phase data.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VoiceLevel {
    pub amplitude: f32,
    pub bands: [u8; VOICE_BANDS],
}

#[derive(Debug, Clone)]
pub enum VoiceUpdate {
    Level(VoiceLevel),
    /// Latest live transcript (`committed` + `tentative`).
    Partial(String),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ModelStatus {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: String,
    pub size_bytes: Option<u64>,
    pub source: String,
}

/// Per-hold observations independent of the live preview channel. A short
/// utterance can first pass the speech gate while stop drains the final audio.
#[derive(Default)]
pub struct CaptureMarks {
    pub(crate) retries: std::sync::atomic::AtomicU8,
    pub(crate) submitted: OnceLock<Instant>,
    pub first_audio: OnceLock<Instant>,
    pub speech: OnceLock<Instant>,
}

impl CaptureMarks {
    fn ended_before_audio(&self) -> bool {
        self.submitted
            .get()
            .is_some_and(|end| self.first_audio.get().is_none_or(|first| first > end))
    }

    fn detected(pending: &mut Option<&Self>) {
        if let Some(marks) = pending.take() {
            let _ = marks.speech.set(Instant::now());
        }
    }
}

/// Abstract voice engine so the session loop stays unit-testable without a
/// physical microphone.
pub trait VoiceEngine: Send + Sync {
    fn is_warm(&self) -> bool {
        false
    }

    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>>;
    fn start_measured(
        &self,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        _marks: Arc<CaptureMarks>,
    ) -> BoxFuture<'_, Result<()>> {
        self.start(updates)
    }
    fn stop(&self) -> BoxFuture<'_, Result<StopOutcome>>;
    fn cancel(&self) -> BoxFuture<'_, Result<()>>;
}

/// Haste's download destination, not necessarily the model in use.
pub fn default_model_path() -> PathBuf {
    models_dir().join(MODEL_FILENAME)
}

/// List microphones for Settings, putting verified non-Bluetooth inputs first.
pub fn list_microphones() -> Vec<String> {
    input::names()
}

/// Resolve the recording route for diagnostics without starting a stream.
pub fn selected_microphone(preferred: Option<&str>, avoid_bluetooth: bool) -> Result<String> {
    input::open_target(preferred, avoid_bluetooth).map(|(_, name)| name)
}

const START_TIMEOUT: Duration = Duration::from_secs(5);
const FINISH_TIMEOUT: Duration = Duration::from_secs(30);

struct ActiveCapture {
    stop: std_mpsc::Sender<()>,
    cancel: CancelToken,
    done: oneshot::Receiver<Result<StopOutcome>>,
    #[cfg(target_os = "macos")]
    duck: Option<crate::actions::Duck>,
}

impl ActiveCapture {
    async fn begin(
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        run: impl FnOnce(Recorder) -> Result<StopOutcome> + Send + 'static,
    ) -> Result<Self> {
        let (stop, stop_rx) = std_mpsc::channel();
        let (ready, started) = oneshot::channel();
        let (result, done) = oneshot::channel();
        let cancel = CancelToken::new();
        let recorder = Recorder {
            isolate: false,
            marks: None,
            ready,
            stop: stop_rx,
            cancel: cancel.clone(),
            updates,
        };
        thread::Builder::new()
            .name("haste-stt".into())
            .spawn(move || {
                let _ = result.send(run(recorder));
            })
            .map_err(|e| Error::new(format!("could not spawn STT worker: {e}")))?;

        let mut capture = Self {
            stop,
            cancel,
            done,
            #[cfg(target_os = "macos")]
            duck: None,
        };
        match tokio::time::timeout(START_TIMEOUT, started).await {
            Ok(Ok(())) => Ok(capture),
            Ok(Err(_)) => {
                // The session or microphone failed before it signalled readiness.
                capture.result().await?;
                Err(Error::new("microphone closed before capture started"))
            }
            Err(_) => Err(Error::new("microphone stream timed out starting")),
        }
    }

    async fn result(&mut self) -> Result<StopOutcome> {
        tokio::time::timeout(FINISH_TIMEOUT, &mut self.done)
            .await
            .map_err(|_| Error::new("speech recognition timed out"))?
            .map_err(|_| Error::new("speech recognition worker exited unexpectedly"))?
    }
}

impl Drop for ActiveCapture {
    fn drop(&mut self) {
        // Also covers a dropped start/stop future, a timeout or engine shutdown.
        self.cancel.cancel();
    }
}

/// Embedded local speech engine backed by `cpal` + `transcribe-cpp`.
pub struct LocalVoiceEngine {
    model_path: Option<PathBuf>,
    preferred_mic: Mutex<Option<String>>,
    model: compute::Cache,
    active: AsyncMutex<Option<ActiveCapture>>,
}

impl LocalVoiceEngine {
    pub fn new(preferred_mic: Option<String>) -> Self {
        Self::init(None, preferred_mic)
    }

    pub fn with_model_path(model_path: PathBuf, preferred_mic: Option<String>) -> Self {
        Self::init(Some(model_path), preferred_mic)
    }

    fn init(model_path: Option<PathBuf>, preferred_mic: Option<String>) -> Self {
        Self {
            model_path,
            preferred_mic: Mutex::new(preferred_mic),
            model: compute::Cache::default(),
            active: AsyncMutex::new(None),
        }
    }

    pub fn set_preferred_mic(&self, name: Option<String>) {
        *self.preferred_mic.lock().unwrap() = name;
    }

    /// Preload the selected decoder without opening a microphone or downloading anything.
    pub async fn warm_up(&self) -> Result<()> {
        if self.active.lock().await.is_some() {
            return Ok(());
        }
        let model = self.model.clone();
        let path = self.model_path.clone();
        tokio::task::spawn_blocking(move || model.warm_up(path))
            .await
            .map_err(|e| Error::new(format!("speech model loader failed: {e}")))?
    }

    fn start_microphone(
        &self,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        marks: Option<Arc<CaptureMarks>>,
    ) -> BoxFuture<'_, Result<()>> {
        let preferred = self.preferred_mic.lock().unwrap().clone();
        Box::pin(
            self.start_with(updates, marks, move |recorder, samples, avoid_bluetooth| {
                recorder
                    .microphone(preferred.as_deref(), avoid_bluetooth, samples)
                    .map(|_| ())
            }),
        )
    }

    async fn start_with(
        &self,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        marks: Option<Arc<CaptureMarks>>,
        source: impl FnOnce(Recorder, &Samples, bool) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let mut active = self.active.lock().await;
        if active.is_some() {
            return Ok(());
        }
        let path = self.model_path.clone();
        let plan = tokio::task::spawn_blocking(move || compute::Plan::resolve(path))
            .await
            .map_err(|e| Error::new(format!("speech model check failed: {e}")))??;
        let capture = self.capture(plan, updates, marks, source).await?;
        // Only a live talk session should touch the system's output device.
        #[cfg(target_os = "macos")]
        let capture = {
            let mut capture = capture;
            capture.duck = crate::actions::Duck::begin();
            capture
        };
        *active = Some(capture);
        Ok(())
    }

    async fn capture(
        &self,
        plan: compute::Plan,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        marks: Option<Arc<CaptureMarks>>,
        source: impl FnOnce(Recorder, &Samples, bool) -> Result<()> + Send + 'static,
    ) -> Result<ActiveCapture> {
        let model = self.model.clone();
        ActiveCapture::begin(updates, move |mut recorder| {
            let avoid_bluetooth = plan.avoid_bluetooth;
            let isolate = plan.isolate;
            recorder.isolate = isolate;
            recorder.marks = marks.clone();
            let updates = recorder.updates.clone();
            let cancel = recorder.cancel.clone();
            // The mic can deliver its first packet and buffer the onset
            // while the native model, session and stream are being set up.
            let recording = recorder
                .start(move |recorder, samples| source(recorder, samples, avoid_bluetooth))?;
            let decoder = model.acquire(plan)?;
            if cancel.is_cancelled() {
                recording.join()?;
                return Ok(StopOutcome::NoSpeech);
            }
            stt_worker(
                &decoder,
                recording,
                updates,
                cancel,
                isolate,
                marks.as_deref(),
            )
        })
        .await
    }
}

impl VoiceEngine for LocalVoiceEngine {
    fn is_warm(&self) -> bool {
        self.model.is_warm()
    }

    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>> {
        self.start_microphone(updates, None)
    }

    fn start_measured(
        &self,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        marks: Arc<CaptureMarks>,
    ) -> BoxFuture<'_, Result<()>> {
        self.start_microphone(updates, Some(marks))
    }

    fn stop(&self) -> BoxFuture<'_, Result<StopOutcome>> {
        Box::pin(async move {
            // Serialize starts through finalization: the model has one compute lease.
            let mut active = self.active.lock().await;
            let Some(mut cap) = active.take() else {
                return Ok(StopOutcome::NoSpeech);
            };
            let _ = cap.stop.send(());
            #[cfg(target_os = "macos")]
            {
                cap.duck = None;
            }
            cap.result().await
        })
    }

    fn cancel(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut active = self.active.lock().await;
            if let Some(mut cap) = active.take() {
                cap.cancel.cancel();
                let _ = cap.stop.send(());
                #[cfg(target_os = "macos")]
                {
                    cap.duck = None;
                }
                cap.result().await?;
            }
            Ok(())
        })
    }
}

fn stt_worker(
    decoder: &compute::Decoder,
    recording: capture::Recording,
    updates: mpsc::UnboundedSender<VoiceUpdate>,
    cancel: CancelToken,
    isolate: bool,
    marks: Option<&CaptureMarks>,
) -> Result<StopOutcome> {
    let options = transcribe_cpp::SessionOptions {
        n_threads: decoder.threads,
        ..Default::default()
    };

    let mut session = decoder
        .model
        .session_with(&options)
        .map_err(|e| Error::new(format!("STT session failed: {e}")))?;
    session.set_cancel_token(&cancel);
    let run_opts = transcribe_cpp::RunOptions {
        language: Some("en".to_string()),
        ..Default::default()
    };
    // Parakeet Unified's 7-frame chunk and 2-frame lookahead keep short
    // commands out of the 2.08 s default window's padded final pass.
    let stream_opts = transcribe_cpp::StreamOptions {
        family: Some(transcribe_cpp::StreamExtension::ParakeetBuffered(
            transcribe_cpp::ParakeetBufferedStreamOptions {
                chunk_ms: Some(560),
                right_ms: Some(160),
                ..Default::default()
            },
        )),
        ..Default::default()
    };
    // Isolation only forwards confirmed speech (including its buffered onset).
    // The pitch-only detector is for unprocessed input; it rejects whispers.
    let mut activity = capture::SpeechActivity::new(marks);
    // The first streaming window often commits no tokens. Decode one short
    // preview on the same session, then give the untouched audio to the stream.
    // Only the stream's final result can lead to insertion or an action.
    const PREVIEW: usize = TARGET_SAMPLE_RATE as usize * 560 / 1000;
    let onset = if updates.is_closed() {
        Vec::new()
    } else {
        recording.prefix(PREVIEW)
    };
    if !isolate {
        activity.observe(&onset);
    }
    let mut speech = !onset.is_empty() && (isolate || activity.detected());
    let mut last_partial = String::new();
    let mut preview = |text: &str| {
        let text = text.trim();
        if !text.is_empty() && text != last_partial && !cancel.is_cancelled() {
            last_partial.clear();
            last_partial.push_str(text);
            let _ = updates.send(VoiceUpdate::Partial(text.to_owned()));
        }
    };
    if speech && onset.len() >= PREVIEW && !cancel.is_cancelled() {
        // A speculative decode is optional; it can't veto the real stream.
        if let Ok(result) = session.run(&onset, &run_opts) {
            preview(&result.text);
        }
    }
    if cancel.is_cancelled() {
        recording.join()?;
        return Ok(StopOutcome::NoSpeech);
    }
    let mut stream = session
        .stream(&run_opts, &stream_opts)
        .map_err(|e| Error::new(format!("STT stream failed: {e}")))?;
    if !onset.is_empty() {
        stream
            .feed(&onset)
            .map_err(|e| Error::new(format!("STT feed failed: {e}")))?;
    }
    drop(onset);
    recording.feed(|chunk| {
        if !isolate {
            activity.observe(chunk);
        }
        speech = isolate || activity.detected();
        let update = stream
            .feed(chunk)
            .map_err(|e| Error::new(format!("STT feed failed: {e}")))?;
        if update.result_changed && speech && !updates.is_closed() {
            preview(&stream.text().full);
        }
        Ok(())
    })?;
    if cancel.is_cancelled() || !speech {
        return Ok(StopOutcome::NoSpeech);
    }
    stream
        .finalize()
        .map_err(|e| Error::new(format!("STT finalize failed: {e}")))?;
    Ok(classify_transcript(&stream.text().full))
}

pub(crate) fn classify_transcript(text: &str) -> StopOutcome {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        StopOutcome::NoSpeech
    } else {
        StopOutcome::Transcript(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_classification() {
        assert_eq!(classify_transcript("  \n "), StopOutcome::NoSpeech);
        assert_eq!(
            classify_transcript(" check console errors "),
            StopOutcome::Transcript("check console errors".into())
        );
    }
}
