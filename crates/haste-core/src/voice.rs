//! Haste Voice: on-device speech recognition powered by NVIDIA Parakeet.
//!
//! - Captures microphone audio directly via `cpal`, resamples to 16 kHz mono
//!   `f32`, and emits smoothed live RMS amplitude (~30 Hz) to drive the pill's
//!   moving holographic shimmer.
//! - Streams chunks into `transcribe-cpp`'s Parakeet Unified English model so
//!   live partial words appear on the pill while you speak, and the final
//!   transcript is ready the moment you release the hotkey.
//! - Reuses a verified local model in place. Downloads require an explicit request.

mod capture;
mod compute;
mod input;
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
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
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

/// Live events emitted while recording so the pill can animate its holo
/// shimmer with voice amplitude and stream partial words in real time.
#[derive(Debug, Clone)]
pub enum VoiceUpdate {
    /// Smoothed microphone amplitude in `[0.0, 1.0]`.
    Level(f32),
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

/// Abstract voice engine so the session loop stays unit-testable without a
/// physical microphone.
pub trait VoiceEngine: Send + Sync {
    fn is_warm(&self) -> bool {
        false
    }

    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>>;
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

        let mut capture = Self { stop, cancel, done };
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
        let active = self.active.lock().await;
        if active.is_none() {
            self.model.prepare(self.model_path.clone()).await?;
        }
        Ok(())
    }

    async fn start_with(
        &self,
        updates: mpsc::UnboundedSender<VoiceUpdate>,
        source: impl FnOnce(Recorder, &Samples, bool) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let mut active = self.active.lock().await;
        if active.is_some() {
            return Ok(());
        }
        let (decoder, avoid_bluetooth) = self.model.prepare(self.model_path.clone()).await?;
        *active = Some(
            ActiveCapture::begin(updates, move |recorder| {
                stt_worker(decoder, recorder, move |recorder, samples| {
                    source(recorder, samples, avoid_bluetooth)
                })
            })
            .await?,
        );
        Ok(())
    }
}

impl VoiceEngine for LocalVoiceEngine {
    fn is_warm(&self) -> bool {
        self.model.is_warm()
    }

    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>> {
        let preferred = self.preferred_mic.lock().unwrap().clone();
        Box::pin(
            self.start_with(updates, move |recorder, samples, avoid_bluetooth| {
                recorder
                    .microphone(preferred.as_deref(), avoid_bluetooth, samples)
                    .map(|_| ())
            }),
        )
    }

    fn stop(&self) -> BoxFuture<'_, Result<StopOutcome>> {
        Box::pin(async move {
            // Serialize starts through finalization: the model has one compute lease.
            let mut active = self.active.lock().await;
            let Some(mut cap) = active.take() else {
                return Ok(StopOutcome::NoSpeech);
            };
            let _ = cap.stop.send(());
            cap.result().await
        })
    }

    fn cancel(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut active = self.active.lock().await;
            if let Some(mut cap) = active.take() {
                cap.cancel.cancel();
                let _ = cap.stop.send(());
                cap.result().await?;
            }
            Ok(())
        })
    }
}

fn stt_worker(
    decoder: Arc<compute::Decoder>,
    recorder: Recorder,
    source: impl FnOnce(Recorder, &Samples) -> Result<()> + Send + 'static,
) -> Result<StopOutcome> {
    let options = transcribe_cpp::SessionOptions {
        n_threads: decoder.threads,
        ..Default::default()
    };

    let mut session = decoder
        .model
        .session_with(&options)
        .map_err(|e| Error::new(format!("STT session failed: {e}")))?;
    let cancel = recorder.cancel.clone();
    session.set_cancel_token(&cancel);
    let run_opts = transcribe_cpp::RunOptions {
        language: Some("en".to_string()),
        ..Default::default()
    };
    let stream_opts = transcribe_cpp::StreamOptions::default();
    let mut stream = session
        .stream(&run_opts, &stream_opts)
        .map_err(|e| Error::new(format!("STT stream failed: {e}")))?;
    let updates = recorder.updates.clone();
    let mut last_partial = String::new();
    let mut speech = capture::SpeechActivity::default();
    recorder.feed(source, |chunk| {
        speech.observe(chunk);
        let update = stream
            .feed(chunk)
            .map_err(|e| Error::new(format!("STT feed failed: {e}")))?;
        if update.result_changed && speech.detected() && !cancel.is_cancelled() {
            let text = stream.text();
            let full = text.full.trim();
            if !full.is_empty() && full != last_partial {
                last_partial.clear();
                last_partial.push_str(full);
                let _ = updates.send(VoiceUpdate::Partial(full.to_owned()));
            }
        }
        Ok(())
    })?;
    if cancel.is_cancelled() || !speech.detected() {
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

pub(crate) fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_and_classification() {
        assert_eq!(compute_rms(&[]), 0.0);
        assert!((compute_rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(classify_transcript("  \n "), StopOutcome::NoSpeech);
        assert_eq!(
            classify_transcript(" check console errors "),
            StopOutcome::Transcript("check console errors".into())
        );
    }
}
