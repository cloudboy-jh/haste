use super::{
    error_text, settings::microphone, Desktop, SessionCommand, SettingsState, SpeechAction,
};
use haste_core::error::{Error, Result};
use haste_core::voice::{self, MicrophoneMode, ModelStatus};
use rune::AppHandle;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{interval_at, Duration, Instant};

impl Desktop {
    pub(super) fn speech(&self, action: SpeechAction, activity: Option<mpsc::Sender<()>>) {
        let app = self.app.clone();
        let engine = self.voice.clone();
        tokio::spawn(async move {
            let _activity = activity;
            let result = resolve(action, &app).await;
            let startup_error = if result.as_ref().is_ok_and(|s| s.installed) {
                engine.warm_up().await.err().map(error_text)
            } else {
                None
            };
            app.update(move |s, _| {
                s.speech_checking = false;
                s.download_progress = None;
                match result {
                    Ok(status) => {
                        s.speech_model = status;
                        s.speech_error = startup_error;
                        s.locating = false;
                    }
                    Err(error) => s.notice = Some(error_text(error)),
                }
                s.sync_tray();
            });
        });
    }

    pub(super) fn test_microphone(
        &self,
        mode: MicrophoneMode,
        request: u64,
        activity: Option<mpsc::Sender<()>>,
    ) {
        let (done, mut result) = oneshot::channel();
        if self.hotkeys.lock().unwrap().is_some() {
            let _ = self
                .commands
                .send(SessionCommand::TestMicrophone(mode, done));
        }
        let app = self.app.clone();
        tokio::spawn(async move {
            let _activity = activity;
            let second = Duration::from_secs(1);
            let mut tick = interval_at(Instant::now() + second, second);
            let mut left = microphone::countdown(mode);
            let outcome = loop {
                tokio::select! {
                    outcome = &mut result => break outcome,
                    _ = tick.tick(), if left > 0 => {
                        left -= 1;
                        app.update(move |s, _| s.mic.tick(request, left));
                    }
                }
            };
            let outcome = outcome.unwrap_or_else(|_| {
                Err(Error::new(
                    "Microphone test unavailable. Check shortcut registration in General.",
                ))
            });
            app.update(move |s, _| s.finish_preview(request, outcome));
        });
    }
}

async fn resolve(action: SpeechAction, app: &AppHandle<SettingsState>) -> Result<ModelStatus> {
    if matches!(action, SpeechAction::Download) {
        let progress = app.clone();
        let mut last = None;
        voice::ensure_model_downloaded(move |bytes, total| {
            let fraction = total.map_or(0.0, |n| (bytes as f32 / n.max(1) as f32).min(1.0));
            let percent = (fraction * 100.0) as u8;
            if last != Some(percent) {
                last = Some(percent);
                progress.update(move |s, _| s.download_progress = Some(fraction));
            }
        })
        .await?;
    }
    tokio::task::spawn_blocking(move || match action {
        SpeechAction::Locate(path) => voice::locate_model(std::path::Path::new(&path)),
        SpeechAction::Automatic => voice::use_automatic_model(),
        SpeechAction::Check | SpeechAction::Download => Ok(voice::refresh_model_status()),
    })
    .await
    .map_err(|_| Error::new("Speech model check interrupted"))?
}
