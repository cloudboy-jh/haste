//! Dictation is an edit of the original selection, never an agent command.
//! A Compi composer must expose that same editable selection: the daemon's
//! prompt, steer and queue operations all send messages, not drafts.

mod format;

use crate::error::{Error, Result};
use crate::native::{self, Field};
use crate::storage::Settings;
use std::sync::{Arc, Mutex};

// Keep only speech, never field contents or a stale destination. Paste Last
// is an explicit new edit and must capture and reserve its own destination.
static LAST: Recall = Recall(Mutex::new(None));

#[derive(Default)]
struct Recall(Mutex<Option<Arc<str>>>);

impl Recall {
    fn remember(&self, raw: &str) -> Result<bool> {
        if raw.trim().is_empty() {
            return Ok(false);
        }
        if !format::valid_text(raw) {
            return Err(Error::new(
                "Dictation contains an invalid control character",
            ));
        }
        *self.0.lock().unwrap() = Some(Arc::from(raw));
        Ok(true)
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

    #[cfg(windows)]
    pub(crate) fn window_id(&self) -> u64 {
        self.0.window_id
    }

    pub(crate) fn is_window_fallback(&self) -> bool {
        self.0.is_window_fallback()
    }
    /// The session holds the PID reservation from press through this edit.
    pub async fn insert(self, raw: &str, settings: &Settings) -> Result<String> {
        // Remember before checking focus: losing focus is the main reason to
        // retry. Never overwrite a newer utterance when polish completes.
        if !LAST.remember(raw)? {
            return Ok(String::new());
        }
        self.deliver(raw, settings).await.map_err(|mut err| {
            let retry = format!(
                "Check the text, then focus a writable field and press {} to paste the last dictation",
                settings.paste_hotkey
            );
            err.fix = Some(match err.fix {
                Some(fix) => format!("{fix}. {retry}"),
                None => retry,
            });
            err
        })
    }

    async fn deliver(self, raw: &str, settings: &Settings) -> Result<String> {
        // The live list can change while recording. Native also validates the
        // exact field, selection and protection status at the point of edit.
        let app = crate::context::process_name_for_pid(self.pid());
        check_destination(app.as_deref(), settings)?;
        let text = format::prepare(raw, self.0.adjacent(), settings).await;
        if !text.is_empty() {
            native::insert(&self.0, &text)?;
        }
        Ok(text)
    }
}

fn check_destination(app: Option<&str>, settings: &Settings) -> Result<()> {
    let Some(name) = app.filter(|name| !name.is_empty()) else {
        return Err(Error::new("Cannot verify the dictation destination"));
    };
    if settings.is_excluded(name) {
        return Err(Error::new("Dictation is disabled for this app"));
    }
    Ok(())
}

pub async fn paste_last(settings: &Settings) -> Result<()> {
    let raw = LAST.last()?;
    let target = capture(settings)?
        .ok_or_else(|| Error::new("Focus a writable field to paste the last dictation"))?;
    let _reservation = crate::control::reserve(target.pid())?;
    target.deliver(&raw, settings).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_survives_undelivered_speech_but_not_an_explicit_clear() {
        let recall = Recall::default();
        recall.remember("previous").unwrap();
        recall.remember("new draft").unwrap();
        assert!(!recall.remember("  ").unwrap());
        assert!(recall.remember("bad\0speech").is_err());
        assert_eq!(&*recall.last().unwrap(), "new draft");
        recall.clear();
        assert!(recall.last().is_err());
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
