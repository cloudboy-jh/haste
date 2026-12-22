//! Dictation edits the original editor, never a command or a message submission.

mod format;

use crate::error::{Error, Result};
use crate::platform::native::{self, Field};
use crate::storage::Settings;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

// Keep only speech, never field contents or a stale destination. Paste Last
// is an explicit new edit and must capture and reserve its own destination.
static LAST: Recall = Recall(Mutex::new(None));

#[derive(Default)]
struct Recall(Mutex<Option<Arc<str>>>);

impl Recall {
    fn remember(&self, raw: Arc<str>) -> Result<Arc<str>> {
        if raw.trim().is_empty() {
            return Err(Error::new("No speech to insert"));
        }
        if !format::valid_text(&raw) {
            return Err(Error::new(
                "Dictation contains an invalid control character",
            ));
        }
        *self.0.lock().unwrap() = Some(Arc::clone(&raw));
        Ok(raw)
    }

    fn last(&self) -> Option<Arc<str>> {
        self.0.lock().unwrap().clone()
    }

    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}

pub fn clear_last() {
    LAST.clear();
}

// Store only confirmed dictation for a permitted target, before polishing.
pub(crate) fn remember(raw: Arc<str>) -> Result<Arc<str>> {
    LAST.remember(raw)
}

pub(crate) fn last() -> Option<Arc<str>> {
    LAST.last()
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
        raw: &str,
        settings: &Settings,
        cancel: CancellationToken,
    ) -> Result<String> {
        // The live list can change while recording. Native also validates the
        // exact field, selection and protection status at the point of edit.
        let reservation = crate::control::reserve(self.pid())?;
        let app = crate::context::process_name_for_pid(self.pid());
        let app = check_destination(app.as_deref(), settings)?;
        let text = if native::terminal(app) {
            terminal_text(raw)?
        } else {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Error::new("Dictation cancelled")),
                text = format::prepare(raw, self.0.adjacent(), settings) => text,
            }
        };
        if text.is_empty() {
            return Err(Error::new("No text left to insert after formatting"));
        }
        tokio::task::spawn_blocking(move || {
            let _reservation = reservation;
            native::insert(&self.0, &text, &cancel)?;
            Ok(text)
        })
        .await
        .map_err(|_| Error::new("Dictation ended unexpectedly. Check the field before retrying"))?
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
    fn retry_survives_undelivered_speech_but_not_an_explicit_clear() {
        let recall = Recall::default();
        recall.remember("previous".into()).unwrap();
        recall.remember("new draft".into()).unwrap();
        assert!(recall.remember("  ".into()).is_err());
        assert!(recall.remember("bad\0speech".into()).is_err());
        assert_eq!(&*recall.last().unwrap(), "new draft");
        recall.clear();
        assert!(recall.last().is_none());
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
