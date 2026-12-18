use super::{Desktop, SessionCommand, SettingsState, SpeechAction, Tab};
use haste_core::error::{Error, Result};
use haste_core::voice::{self, ModelStatus};
use rune::AppHandle;
use tokio::sync::{mpsc, oneshot};

impl Desktop {
    pub(super) fn speech(&self, action: SpeechAction, activity: Option<mpsc::Sender<()>>) {
        let app = self.app.clone();
        let engine = self.voice.clone();
        tokio::spawn(async move {
            let _activity = activity;
            let result = resolve(action, &app).await;
            let startup_error = if result.as_ref().is_ok_and(|s| s.installed) {
                engine.warm_up().await.err().map(message)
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
                    Err(error) => s.notice = Some(message(error)),
                }
            });
        });
    }

    pub(super) fn test_microphone(&self, activity: Option<mpsc::Sender<()>>) {
        let (done, result) = oneshot::channel();
        if self.hotkeys.lock().unwrap().is_some() {
            let _ = self.commands.send(SessionCommand::TestMicrophone(done));
        }
        let app = self.app.clone();
        tokio::spawn(async move {
            let _activity = activity;
            let notice = match result.await {
                Ok(Ok(peak)) if peak > 0.0 => {
                    format!("Input detected. Peak level: {:.0}%.", peak * 100.0)
                }
                Ok(Ok(_)) => "No signal detected. Check your input and mute switch.".into(),
                Ok(Err(error)) => message(error),
                Err(_) => {
                    "Microphone test unavailable. Check shortcut registration in General.".into()
                }
            };
            app.update(move |s, _| {
                s.mic_testing = false;
                if matches!(s.tab, Tab::Dictation | Tab::Appearance) {
                    s.notice = Some(notice);
                }
            });
        });
    }
}

fn message(error: Error) -> String {
    match error.fix {
        Some(fix) => format!("{} {fix}", error.message),
        None => error.message,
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
