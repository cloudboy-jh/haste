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

use crate::error::{Error, Result};
use crate::storage::models_dir;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::future::BoxFuture;
use futures_util::StreamExt;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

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
    let installed = meta.as_ref().map(|m| m.is_file() && m.len() > 10_000_000).unwrap_or(false);
    ModelStatus {
        id: MODEL_ID.to_string(),
        name: MODEL_DISPLAY_NAME.to_string(),
        installed,
        path: path.display().to_string(),
        size_bytes: meta.map(|m| m.len()),
    }
}

/// Enumerate available OS input microphones for Settings → General.
pub fn list_microphones() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for dev in devices {
        if let Ok(desc) = dev.description() {
            let name = desc.name().to_string();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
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

    let resp = client
        .get(MODEL_DOWNLOAD_URL)
        .send()
        .await
        .map_err(|e| {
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

enum WorkerCmd {
    Samples(Vec<f32>),
    Stop(std_mpsc::Sender<Result<StopOutcome>>),
    Cancel,
}

struct ActiveCapture {
    /// Kept alive on a dedicated thread because `cpal::Stream` is `!Send`.
    stop_audio: Arc<AtomicBool>,
    audio_join: Option<std::thread::JoinHandle<()>>,
    worker_tx: std_mpsc::Sender<WorkerCmd>,
    worker_join: Option<std::thread::JoinHandle<()>>,
}

/// Embedded local speech engine backed by `cpal` + `transcribe-cpp`.
pub struct LocalVoiceEngine {
    model_path: PathBuf,
    preferred_mic: Mutex<Option<String>>,
    model: Mutex<Option<Arc<transcribe_cpp::Model>>>,
    active: Mutex<Option<ActiveCapture>>,
}

impl LocalVoiceEngine {
    pub fn new(preferred_mic: Option<String>) -> Self {
        Self::with_model_path(default_model_path(), preferred_mic)
    }

    pub fn with_model_path(model_path: PathBuf, preferred_mic: Option<String>) -> Self {
        Self {
            model_path,
            preferred_mic: Mutex::new(preferred_mic),
            model: Mutex::new(None),
            active: Mutex::new(None),
        }
    }

    pub fn set_preferred_mic(&self, name: Option<String>) {
        *self.preferred_mic.lock().unwrap() = name;
    }

    /// Load the GGUF model lazily on first capture (stays resident afterward
    /// so every subsequent hotkey press starts instantly).
    fn ensure_loaded(&self) -> Result<Arc<transcribe_cpp::Model>> {
        let mut slot = self.model.lock().unwrap();
        if let Some(m) = slot.as_ref() {
            return Ok(m.clone());
        }
        if !self.model_path.is_file() {
            return Err(Error::with_fix(
                format!(
                    "speech model not found at {}",
                    self.model_path.display()
                ),
                "run `haste model download` or open Settings → General to download Parakeet Unified English",
            ));
        }
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            transcribe_cpp::init_logging();
            let _ = transcribe_cpp::init_backends_default();
        });
        let opts = transcribe_cpp::ModelOptions::default();
        let loaded = transcribe_cpp::Model::load_with(&self.model_path, &opts).map_err(|e| {
            Error::with_fix(
                format!("could not load Parakeet model: {e}"),
                "re-download the model with `haste model download`",
            )
        })?;
        let arc = Arc::new(loaded);
        *slot = Some(arc.clone());
        Ok(arc)
    }
}

impl VoiceEngine for LocalVoiceEngine {
    fn start(&self, updates: mpsc::UnboundedSender<VoiceUpdate>) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            // If already recording, do nothing (matches idempotent start).
            if self.active.lock().unwrap().is_some() {
                return Ok(());
            }

            let model = self.ensure_loaded()?;
            let preferred_mic = self.preferred_mic.lock().unwrap().clone();
            let (worker_tx, worker_rx) = std_mpsc::channel::<WorkerCmd>();

            // Dedicated transcribe-cpp streaming worker thread.
            let updates_for_worker = updates.clone();
            let worker_join = std::thread::Builder::new()
                .name("haste-stt".to_string())
                .spawn(move || stt_worker(model, worker_rx, updates_for_worker))
                .map_err(|e| Error::new(format!("could not spawn STT worker: {e}")))?;

            // Dedicated cpal capture thread (`cpal::Stream` is !Send on Windows).
            let stop_audio = Arc::new(AtomicBool::new(false));
            let stop_flag = stop_audio.clone();
            let samples_tx = worker_tx.clone();
            let (ready_tx, ready_rx) = std_mpsc::channel::<Result<()>>();
            let audio_join = std::thread::Builder::new()
                .name("haste-mic".to_string())
                .spawn(move || {
                    audio_capture_thread(preferred_mic, stop_flag, samples_tx, updates, ready_tx)
                })
                .map_err(|e| Error::new(format!("could not spawn mic thread: {e}")))?;

            match ready_rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => {
                    *self.active.lock().unwrap() = Some(ActiveCapture {
                        stop_audio,
                        audio_join: Some(audio_join),
                        worker_tx,
                        worker_join: Some(worker_join),
                    });
                    Ok(())
                }
                Ok(Err(e)) => {
                    let _ = worker_tx.send(WorkerCmd::Cancel);
                    let _ = audio_join.join();
                    let _ = worker_join.join();
                    Err(e)
                }
                Err(_) => {
                    stop_audio.store(true, Ordering::Release);
                    let _ = worker_tx.send(WorkerCmd::Cancel);
                    Err(Error::new("microphone stream timed out starting"))
                }
            }
        })
    }

    fn stop(&self) -> BoxFuture<'_, Result<StopOutcome>> {
        Box::pin(async move {
            let active = self.active.lock().unwrap().take();
            let Some(mut cap) = active else {
                return Ok(StopOutcome::NoSpeech);
            };
            tokio::task::spawn_blocking(move || {
                // Stop mic first so final audio chunk is sent before Stop.
                cap.stop_audio.store(true, Ordering::Release);
                if let Some(j) = cap.audio_join.take() {
                    let _ = j.join();
                }
                let (reply_tx, reply_rx) = std_mpsc::channel();
                let _ = cap.worker_tx.send(WorkerCmd::Stop(reply_tx));
                let res = reply_rx
                    .recv_timeout(Duration::from_secs(30))
                    .unwrap_or(Ok(StopOutcome::NoSpeech));
                if let Some(j) = cap.worker_join.take() {
                    let _ = j.join();
                }
                res
            })
            .await
            .map_err(|e| Error::new(format!("STT finalize panicked: {e}")))?
        })
    }

    fn cancel(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let active = self.active.lock().unwrap().take();
            if let Some(mut cap) = active {
                let _ = tokio::task::spawn_blocking(move || {
                    cap.stop_audio.store(true, Ordering::Release);
                    let _ = cap.worker_tx.send(WorkerCmd::Cancel);
                    if let Some(j) = cap.audio_join.take() {
                        let _ = j.join();
                    }
                    if let Some(j) = cap.worker_join.take() {
                        let _ = j.join();
                    }
                })
                .await;
            }
            Ok(())
        })
    }
}

fn stt_worker(
    model: Arc<transcribe_cpp::Model>,
    rx: std_mpsc::Receiver<WorkerCmd>,
    updates: mpsc::UnboundedSender<VoiceUpdate>,
) {
    let mut session = match model.session_with(&transcribe_cpp::SessionOptions::default()) {
        Ok(s) => s,
        Err(e) => {
            while let Ok(cmd) = rx.recv() {
                if let WorkerCmd::Stop(reply) = cmd {
                    let _ = reply.send(Err(Error::new(format!("STT session failed: {e}"))));
                    return;
                }
                if matches!(cmd, WorkerCmd::Cancel) {
                    return;
                }
            }
            return;
        }
    };

    let run_opts = transcribe_cpp::RunOptions {
        language: Some("en".to_string()),
        ..Default::default()
    };
    let stream_opts = transcribe_cpp::StreamOptions::default();
    let mut stream = match session.stream(&run_opts, &stream_opts) {
        Ok(s) => s,
        Err(e) => {
            while let Ok(cmd) = rx.recv() {
                if let WorkerCmd::Stop(reply) = cmd {
                    let _ = reply.send(Err(Error::new(format!("STT stream failed: {e}"))));
                    return;
                }
                if matches!(cmd, WorkerCmd::Cancel) {
                    return;
                }
            }
            return;
        }
    };

    let mut last_partial = String::new();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            WorkerCmd::Samples(chunk) => {
                if chunk.is_empty() {
                    continue;
                }
                if stream.feed(&chunk).is_ok() {
                    let full = stream.text().full.trim().to_string();
                    if !full.is_empty() && full != last_partial {
                        last_partial = full.clone();
                        let _ = updates.send(VoiceUpdate::Partial(full));
                    }
                }
            }
            WorkerCmd::Stop(reply) => {
                let res = match stream.finalize() {
                    Ok(_) => {
                        let final_text = stream.text().full.trim().to_string();
                        Ok(classify_transcript(&final_text))
                    }
                    Err(e) => Err(Error::new(format!("STT finalize failed: {e}"))),
                };
                let _ = reply.send(res);
                return;
            }
            WorkerCmd::Cancel => return,
        }
    }
}

fn audio_capture_thread(
    preferred_mic: Option<String>,
    stop: Arc<AtomicBool>,
    samples_tx: std_mpsc::Sender<WorkerCmd>,
    updates: mpsc::UnboundedSender<VoiceUpdate>,
    ready_tx: std_mpsc::Sender<Result<()>>,
) {
    let host = cpal::default_host();
    let device = preferred_mic
        .as_deref()
        .and_then(|wanted| {
            host.input_devices().ok()?.find(|d| {
                d.description()
                    .ok()
                    .map(|desc| desc.name().eq_ignore_ascii_case(wanted))
                    .unwrap_or(false)
            })
        })
        .or_else(|| host.default_input_device());

    let Some(device) = device else {
        let _ = ready_tx.send(Err(Error::with_fix(
            "no microphone input device found",
            "connect a microphone and check OS privacy settings",
        )));
        return;
    };

    let config = match device.default_input_config() {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(Error::new(format!(
                "could not query microphone format: {e}"
            ))));
            return;
        }
    };

    let channels = config.channels() as usize;
    let src_rate = config.sample_rate();
    let sample_format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();

    let state = Arc::new(Mutex::new(ResampleState::new(src_rate, TARGET_SAMPLE_RATE)));
    let level_state = Arc::new(Mutex::new((0.0f32, Instant::now())));

    let handle_mono = move |mono: &[f32]| {
        if mono.is_empty() {
            return;
        }
        // Compute smoothed RMS level (~30 Hz) for the pill's holo shimmer.
        let rms = compute_rms(mono);
        {
            let mut st = level_state.lock().unwrap();
            let norm = (rms * 6.5).clamp(0.0, 1.0);
            st.0 = st.0 * 0.55 + norm * 0.45;
            if st.1.elapsed() >= Duration::from_millis(33) {
                st.1 = Instant::now();
                let _ = updates.send(VoiceUpdate::Level(st.0));
            }
        }
        // Resample to 16 kHz mono f32 and ship ~80 ms chunks to transcribe-cpp.
        let mut rs = state.lock().unwrap();
        rs.push(mono);
        if rs.out_buf.len() >= 1280 {
            let chunk = std::mem::take(&mut rs.out_buf);
            let _ = samples_tx.send(WorkerCmd::Samples(chunk));
        }
    };

    let err_fn = |err| {
        eprintln!("haste mic stream error: {err}");
    };

    let stream = match sample_format {
        cpal::SampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _| {
                let mono = downmix_f32(data, channels);
                handle_mono(&mono);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _| {
                let mono = downmix_i16(data, channels);
                handle_mono(&mono);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            stream_config,
            move |data: &[u16], _| {
                let mono = downmix_u16(data, channels);
                handle_mono(&mono);
            },
            err_fn,
            None,
        ),
        other => {
            let _ = ready_tx.send(Err(Error::new(format!(
                "unsupported microphone sample format: {other:?}"
            ))));
            return;
        }
    };

    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            let _ = ready_tx.send(Err(Error::with_fix(
                format!("could not open microphone stream: {e}"),
                "check OS microphone permissions",
            )));
            return;
        }
    };

    if let Err(e) = stream.play() {
        let _ = ready_tx.send(Err(Error::new(format!(
            "could not start microphone capture: {e}"
        ))));
        return;
    }

    let _ = ready_tx.send(Ok(()));
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(stream);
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

fn downmix_f32(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    let inv = 1.0 / channels as f32;
    data.chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() * inv)
        .collect()
}

fn downmix_i16(data: &[i16], channels: usize) -> Vec<f32> {
    let inv = 1.0 / (channels.max(1) as f32 * 32768.0);
    data.chunks_exact(channels.max(1))
        .map(|frame| frame.iter().map(|s| *s as f32).sum::<f32>() * inv)
        .collect()
}

fn downmix_u16(data: &[u16], channels: usize) -> Vec<f32> {
    let inv = 1.0 / (channels.max(1) as f32 * 32768.0);
    data.chunks_exact(channels.max(1))
        .map(|frame| frame.iter().map(|s| *s as f32 - 32768.0).sum::<f32>() * inv)
        .collect()
}

/// Simple stateful linear resampler from device sample rate (e.g. 48 kHz) to
/// 16 kHz mono f32.
struct ResampleState {
    step: f64,
    pos: f64,
    prev: f32,
    out_buf: Vec<f32>,
}

impl ResampleState {
    fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            step: (src_rate.max(1) as f64) / (dst_rate.max(1) as f64),
            pos: 0.0,
            prev: 0.0,
            out_buf: Vec::with_capacity(2048),
        }
    }

    fn push(&mut self, input: &[f32]) {
        if input.is_empty() {
            return;
        }
        if (self.step - 1.0).abs() < 1e-6 {
            self.out_buf.extend_from_slice(input);
            self.prev = *input.last().unwrap();
            return;
        }
        let len = input.len() as f64;
        while self.pos < len {
            let idx = self.pos.floor() as usize;
            let frac = (self.pos - idx as f64) as f32;
            let a = if idx == 0 { self.prev } else { input[idx - 1] };
            let b = input[idx.min(input.len() - 1)];
            self.out_buf.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        self.pos -= len;
        self.prev = *input.last().unwrap();
    }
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
    fn resampler_converts_48khz_to_16khz() {
        let mut rs = ResampleState::new(48_000, 16_000);
        let input = vec![0.5f32; 4800]; // 100 ms at 48 kHz
        rs.push(&input);
        assert!((rs.out_buf.len() as i32 - 1600).abs() <= 2);
        assert!((rs.out_buf[100] - 0.5).abs() < 1e-4);
    }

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
