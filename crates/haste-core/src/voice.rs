//! Standalone on-device speech engine (`cpal` + `transcribe-cpp`, Parakeet
//! Unified English — the same brain as Hex, with zero Hex dependency).
//!
//! - Captures microphone audio directly via `cpal`, resamples to 16 kHz mono
//!   `f32`, and emits smoothed live RMS amplitude (~30 Hz) to drive the pill's
//!   moving holographic shimmer.
//! - Streams chunks into `transcribe-cpp`'s Parakeet Unified English model so
//!   live partial words appear on the pill while you speak, and the final
//!   transcript is ready the moment you release the hotkey.
//! - Auto-downloads the Q8_0 GGUF model on first use into `models_dir()`.

mod capture;
mod compute;
mod input;

use crate::error::{Error, Result};
use crate::storage::models_dir;
use capture::{Recorder, Samples};
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use transcribe_cpp::CancelToken;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
pub const MODEL_ID: &str = "parakeet-unified-en";
pub const MODEL_DISPLAY_NAME: &str = "Parakeet Unified English (0.6B Q8_0)";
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

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: String,
    pub size_bytes: Option<u64>,
}

/// Abstract voice engine so the session loop stays unit-testable without a
/// physical microphone.
pub trait VoiceEngine: Send + Sync {
    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>>;
    fn stop(&self) -> BoxFuture<'_, Result<StopOutcome>>;
    fn cancel(&self) -> BoxFuture<'_, Result<()>>;
}

/// Path where Parakeet Unified English is stored.
pub fn default_model_path() -> PathBuf {
    models_dir().join(MODEL_FILENAME)
}

pub fn model_status() -> ModelStatus {
    let path = default_model_path();
    let meta = std::fs::metadata(&path).ok();
    let installed = meta
        .as_ref()
        .map(|m| m.is_file() && m.len() > 10_000_000)
        .unwrap_or(false);
    ModelStatus {
        id: MODEL_ID.to_string(),
        name: MODEL_DISPLAY_NAME.to_string(),
        installed,
        path: path.display().to_string(),
        size_bytes: meta.map(|m| m.len()),
    }
}

/// List microphones for Settings, putting verified non-Bluetooth inputs first.
pub fn list_microphones() -> Vec<String> {
    input::names()
}

/// Download Parakeet Unified English atomically (`.partial` → final) if not
/// already present. `on_progress(downloaded_bytes, total_bytes)` is invoked
/// periodically.
pub async fn ensure_model_downloaded(
    mut on_progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let dest = default_model_path();
    if model_status().installed {
        return Ok(dest);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| Error::new(format!("could not create {}: {e}", parent.display())))?;
    }
    let partial = dest.with_extension("gguf.partial");

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| Error::new(format!("http client: {e}")))?;

    let resp = client.get(MODEL_DOWNLOAD_URL).send().await.map_err(|e| {
        Error::with_fix(
            format!("failed to download Parakeet speech model: {e}"),
            "check your internet connection and retry",
        )
    })?;
    if !resp.status().is_success() {
        return Err(Error::with_fix(
            format!("model download returned HTTP {}", resp.status()),
            "retry from Settings → General or `haste model download`",
        ));
    }

    let total = resp.content_length();
    let mut file = tokio::fs::File::create(&partial)
        .await
        .map_err(|e| Error::new(format!("could not create {}: {e}", partial.display())))?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_report = Instant::now();

    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Error::new(format!("model download interrupted: {e}")))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| Error::new(format!("write failed: {e}")))?;
        downloaded += chunk.len() as u64;
        if last_report.elapsed() >= Duration::from_millis(120) {
            on_progress(downloaded, total);
            last_report = Instant::now();
        }
    }
    file.flush()
        .await
        .map_err(|e| Error::new(format!("flush failed: {e}")))?;
    drop(file);
    on_progress(downloaded, total);

    std::fs::rename(&partial, &dest).map_err(|e| {
        Error::new(format!(
            "could not move downloaded model into {}: {e}",
            dest.display()
        ))
    })?;
    Ok(dest)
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
    model_path: PathBuf,
    preferred_mic: Mutex<Option<String>>,
    model: compute::Cache,
    active: AsyncMutex<Option<ActiveCapture>>,
}

impl LocalVoiceEngine {
    pub fn new(preferred_mic: Option<String>) -> Self {
        Self::with_model_path(default_model_path(), preferred_mic)
    }

    pub fn with_model_path(model_path: PathBuf, preferred_mic: Option<String>) -> Self {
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
    recorder.feed(source, |chunk| {
        let update = stream
            .feed(chunk)
            .map_err(|e| Error::new(format!("STT feed failed: {e}")))?;
        if update.result_changed && !cancel.is_cancelled() {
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
    if cancel.is_cancelled() {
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

/// Verify `path` points to a usable file (helper for tests & doctor).
pub fn model_file_ready(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 10_000_000)
        .unwrap_or(false)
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
