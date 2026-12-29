//! Dictation edits a verified destination, never a command or a message submission.

mod format;

use crate::error::{Error, Result};
use crate::platform::native::{self, Field};
use crate::storage::Settings;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

// Keep only speech, never field contents or a stale destination. Paste Last
// is an explicit new edit and must capture and reserve its own destination.
static LAST: Mutex<Recall> = Mutex::new(Recall {
    speech: None,
    pending: None,
});

#[derive(Default)]
struct Recall {
    speech: Option<Arc<str>>,
    pending: Option<Pending>,
}

struct Pending {
    id: String,
    text: Arc<str>,
    started: std::time::SystemTime,
}

pub const INSERT_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);

impl Pending {
    fn active(&self) -> bool {
        self.started.elapsed().is_ok_and(|age| age < INSERT_WINDOW)
    }
}

pub(crate) enum Words {
    Speech(Arc<str>),
    Saved(Arc<str>),
}

impl Words {
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Speech(text) => text,
            Self::Saved(text) => text,
        }
    }
}

fn validate(raw: &str) -> Result<()> {
    if raw.trim().is_empty() {
        return Err(Error::new("No speech to insert"));
    }
    if !format::valid_text(raw) {
        return Err(Error::new(
            "Dictation contains an invalid control character",
        ));
    }
    Ok(())
}

impl Recall {
    fn remember(&mut self, raw: Arc<str>) -> Result<Arc<str>> {
        validate(&raw)?;
        self.speech = Some(Arc::clone(&raw));
        self.pending = None;
        Ok(raw)
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    fn prepare(&mut self, id: &str, text: &str) -> Result<()> {
        validate(text)?;
        self.pending = Some(Pending {
            id: id.to_owned(),
            text: text.into(),
            started: std::time::SystemTime::now(),
        });
        Ok(())
    }

    fn take(&mut self) -> Result<Option<Words>> {
        if let Some(pending) = self.pending.take() {
            // An expired shortcut must not silently insert a different draft.
            if !pending.active() {
                return Err(Error::new(
                    "Insert again expired. Select it again in History.",
                ));
            }
            return Ok(Some(Words::Saved(pending.text)));
        }
        Ok(self.speech.clone().map(Words::Speech))
    }
}

/// One explicit Paste Last press can use this selection instead of the latest
/// speech. This neither touches the clipboard nor captures or edits a field.
pub fn prepare_insert(entry: &crate::storage::DictationEntry) -> Result<()> {
    LAST.lock().unwrap().prepare(&entry.id, &entry.text)
}

pub fn insert_pending(id: &str) -> bool {
    LAST.lock()
        .unwrap()
        .pending
        .as_ref()
        .is_some_and(|pending| pending.id == id && pending.active())
}

pub fn cancel_insert() {
    LAST.lock().unwrap().pending = None;
}

pub fn clear_last() {
    LAST.lock().unwrap().clear();
}

// Store only confirmed dictation for a permitted target, before polishing.
pub(crate) fn remember(raw: Arc<str>) -> Result<Arc<str>> {
    LAST.lock().unwrap().remember(raw)
}

pub(crate) fn take_for_paste() -> Result<Option<Words>> {
    LAST.lock().unwrap().take()
}

pub(crate) fn retry(mut error: Error, settings: &Settings) -> Error {
    let retry = format!(
        "If the words are missing, click in the field and press {}.",
        crate::hotkey::shortcut_label(&settings.paste_hotkey)
    );
    error.fix = Some(match error.fix {
        Some(fix) => format!("{fix}. {retry}"),
        None => retry,
    });
    error
}

async fn reserve(
    pid: u32,
    cancel: &CancellationToken,
    retries: &mut u8,
) -> Result<crate::control::Reservation> {
    loop {
        // reserve is a non-blocking per-app lock. Never retry native::insert.
        match crate::control::reserve(pid) {
            Ok(lock) => return Ok(lock),
            Err(busy) => {
                let Some(delay) = crate::error::retry_delay(retries) else {
                    return Err(busy);
                };
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(Error::new("Dictation cancelled")),
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }
}

pub struct Target(Field);

/// `None` means the foreground isn't editable. Protected fields are errors.
pub fn capture(settings: &Settings) -> Result<Option<Target>> {
    native::focused_with(settings).map(|field| field.map(Target))
}

impl Target {
    pub fn pid(&self) -> u32 {
        self.0.pid
    }

    pub(crate) fn matches_press(&self, press: crate::context::Press) -> bool {
        self.0.matches_press(press)
    }

    /// Only an explicit edit reserves the app, never a speculative field read.
    pub(crate) async fn insert(
        self,
        words: &Words,
        settings: &Settings,
        cancel: CancellationToken,
        trace: &mut crate::trace::Trace,
    ) -> Result<String> {
        // The live list can change while recording. Native also validates the
        // exact field, selection and protection status at the point of edit.
        let reservation = reserve(self.pid(), &cancel, &mut trace.retries).await?;
        let app = crate::context::process_name_for_pid(self.pid());
        let app = check_destination(app.as_deref(), settings)?;
        let text = match words {
            _ if native::terminal(app) => terminal_text(words.text())?,
            // History already contains the user's text. Do not polish it a
            // second time or reinterpret it against a changed vocabulary.
            Words::Saved(text) => text.to_string(),
            Words::Speech(raw) => tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Error::new("Dictation cancelled")),
                text = format::prepare(raw, self.0.adjacent(), settings, &mut trace.report) => text,
            },
        };
        if text.is_empty() {
            return Err(Error::new("No text left to insert after formatting"));
        }
        let start = std::time::Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            native::insert(&self.0, &text, &cancel)?;
            Ok(text)
        })
        .await
        .unwrap_or_else(|_| Err(Error::new("uncertain: dictation ended unexpectedly")));
        trace.report.attempts.push(crate::storage::events::Attempt {
            action: "type_text".into(),
            strategy: if cfg!(windows) {
                "win32"
            } else {
                "accessibility"
            }
            .into(),
            requested: 1,
            completed: u32::from(result.is_ok()),
            ms: start.elapsed().as_millis() as u64,
            code: result
                .as_ref()
                .err()
                .map_or("ok", |e| crate::control::code(&e.message))
                .into(),
        });
        result
    }
}

// Neither terminal nor phone dictation may trigger submission or completion.
pub(crate) fn single_line(raw: &str) -> bool {
    !raw.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

// A terminal still has to expose a writable field and exact selection.
fn terminal_text(raw: &str) -> Result<String> {
    if !single_line(raw) {
        return Err(Error::new(
            "Terminal dictation must be a single line without tabs",
        ));
    }
    Ok(raw.to_owned())
}

fn check_destination<'a>(app: Option<&'a str>, settings: &Settings) -> Result<&'a str> {
    let Some(name) = app.filter(|name| !name.is_empty()) else {
        return Err(Error::new("Cannot verify the dictation destination"));
    };
    if settings.is_excluded(name) {
        return Err(Error::new("Dictation is disabled for this app"));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_mic_and_busy_editor_share_one_budget() {
        let mut retries = 0;
        assert!(crate::error::retry_delay(&mut retries).is_some());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let pid = u32::MAX - 7;
        let held = crate::control::reserve(pid).unwrap();
        let cancel = CancellationToken::new();
        assert!(runtime
            .block_on(reserve(pid, &cancel, &mut retries))
            .is_err());
        assert_eq!(retries, 2);
        drop(held);
        assert!(runtime
            .block_on(reserve(pid, &cancel, &mut retries))
            .is_ok());
    }

    #[test]
    fn retry_survives_undelivered_speech_but_not_an_explicit_clear() {
        let mut recall = Recall::default();
        recall.remember("previous".into()).unwrap();
        recall.remember("new draft".into()).unwrap();
        assert!(recall.remember("  ".into()).is_err());
        assert!(recall.remember("bad\0speech".into()).is_err());
        assert_eq!(recall.take().unwrap().unwrap().text(), "new draft");
        recall.clear();
        assert!(recall.take().unwrap().is_none());
    }

    #[test]
    fn history_is_verbatim_once_and_never_replaces_later_speech() {
        let mut recall = Recall::default();
        recall.remember("latest".into()).unwrap();
        assert!(recall.prepare("a", "bad\0speech").is_err());
        recall.prepare("a", "literal comma").unwrap();
        assert!(matches!(recall.take(), Ok(Some(Words::Saved(text))) if &*text == "literal comma"));
        assert_eq!(recall.take().unwrap().unwrap().text(), "latest");

        recall.prepare("a", "old").unwrap();
        recall.remember("newer".into()).unwrap();
        assert_eq!(recall.take().unwrap().unwrap().text(), "newer");

        recall.prepare("a", "old").unwrap();
        recall.pending.as_mut().unwrap().started -= INSERT_WINDOW;
        assert!(recall.take().is_err());
        assert_eq!(recall.take().unwrap().unwrap().text(), "newer");

        recall.prepare("a", "old").unwrap();
        recall.clear();
        assert!(recall.take().unwrap().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn retry_names_the_actual_mac_keys_including_custom_bindings() {
        let mut settings = Settings::default();
        for (binding, keys) in [
            ("ctrl+alt+shift+v", "Control+Option+Shift+V"),
            ("win+shift+p", "Command+Shift+P"),
        ] {
            settings.paste_hotkey = binding.into();
            let error = retry(Error::new("No edit"), &settings);
            assert!(error.fix.unwrap().contains(keys));
        }
    }

    #[test]
    fn terminal_commands_never_get_reformatted_or_submitted() {
        assert_eq!(terminal_text("echo api comma").unwrap(), "echo api comma");
        for raw in ["echo one\r", "echo one\ntwo", "git\t", "echo\u{2028}two"] {
            assert!(terminal_text(raw).is_err());
        }
    }

    #[test]
    fn exclusions_apply_even_if_they_changed_during_recording() {
        let mut settings = Settings::default();
        assert!(check_destination(Some("draft.exe"), &settings).is_ok());
        settings.excluded_apps.push("Draft".into());
        for app in [None, Some(""), Some("DRAFT.EXE"), Some("Bitwarden.exe")] {
            assert!(check_destination(app, &settings).is_err());
        }
    }
}
