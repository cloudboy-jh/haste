//! Dictation is an edit of the original selection, never an agent command.
//! A Compi composer must expose that same editable selection: the daemon's
//! prompt, steer and queue operations all send messages, not drafts.

mod format;

use crate::error::{Error, Result};
use crate::native::{self, Field};
use crate::storage::Settings;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

// Keep only speech, never field contents or a stale destination. Paste Last
// is an explicit new edit and must capture and reserve its own destination.
static LAST: Recall = Recall(Mutex::new(None));

#[derive(Default)]
struct Recall(Mutex<Option<Arc<str>>>);

impl Recall {
    fn remember(&self, raw: &str) -> Result<Arc<str>> {
        if raw.trim().is_empty() {
            return Err(Error::new("No speech to insert"));
        }
        if !format::valid_text(raw) {
            return Err(Error::new(
                "Dictation contains an invalid control character",
            ));
        }
        let text = Arc::from(raw);
        *self.0.lock().unwrap() = Some(Arc::clone(&text));
        Ok(text)
    }

    fn last(&self) -> Result<Arc<str>> {
        self.0
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| Error::new("No dictation to paste yet"))
    }

    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}

pub fn clear_last() {
    LAST.clear();
}

// Store only confirmed dictation, synchronously at final recognition. Neither
// cancelled edits nor a late polish can overwrite a later clear or utterance.
pub(crate) fn remember(raw: &str) -> Result<Arc<str>> {
    LAST.remember(raw)
}

pub(crate) fn last() -> Result<Arc<str>> {
    LAST.last()
}

pub(crate) fn retry(mut error: Error, settings: &Settings) -> Error {
    let retry = format!(
        "Check the text, then focus a writable field and press {} to paste the last dictation",
        settings.paste_hotkey
    );
    error.fix = Some(match error.fix {
        Some(fix) => format!("{fix}. {retry}"),
        None => retry,
    });
    error
}

pub struct Target(Field);

/// `None` means the foreground isn't editable. A protected or excluded target
/// is an error, not permission to interpret the speech as an agent request.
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

    /// The session keeps the reservation until the worker confirms the edit.
    pub(crate) async fn insert(
        self,
        raw: &str,
        settings: &Settings,
        cancel: CancellationToken,
    ) -> Result<String> {
        // The live list can change while recording. Native also validates the
        // exact field, selection and protection status at the point of edit.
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
            native::insert(&self.0, &text, &cancel)?;
            Ok(text)
        })
        .await
        .map_err(|_| Error::new("Dictation ended unexpectedly. Check the field before retrying"))?
    }
}

// Never turn speech into submission, completion or a different command.
// A terminal still has to expose a writable field and exact selection.
fn terminal_text(raw: &str) -> Result<String> {
    if raw.chars().any(char::is_control) || raw.contains(['\u{2028}', '\u{2029}']) {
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
        recall.remember("previous").unwrap();
        recall.remember("new draft").unwrap();
        assert!(recall.remember("  ").is_err());
        assert!(recall.remember("bad\0speech").is_err());
        assert_eq!(&*recall.last().unwrap(), "new draft");
        recall.clear();
        assert!(recall.last().is_err());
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
