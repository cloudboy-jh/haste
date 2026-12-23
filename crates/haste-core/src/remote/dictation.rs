//! A phone edit is a one-use capability for the original Mac editor. No
//! transcript, field content or AX object goes into a session or a receipt.
use super::{snapshot, Outcome};
use crate::error::Error;
use crate::platform::{macos, native};
use crate::{clipboard, control, dictation};
use tokio::sync::{oneshot, Semaphore};
use tokio_util::sync::CancellationToken;

const FIELD: &str = "Click in a writable, unprotected text field on your Mac and try again.";
const CHANGED: &str = "The Mac field or selection changed. Place the caret and dictate again.";
const BUSY: &str = "The Mac is already working on a dictation. Try again shortly.";

// Keep the live, non-Send AX reference on its owning worker. Even a sequence
// of cancelled preparations cannot accumulate workers stuck in AX queries.
static WORKER: Semaphore = Semaphore::const_new(1);

pub(super) struct Target(oneshot::Sender<Edit>);

struct Edit {
    text: String,
    cancel: CancellationToken,
    receipt: oneshot::Sender<Outcome>,
}

struct Destination {
    field: native::Field,
    original: macos::Ax,
}

impl Destination {
    fn capture() -> Result<Option<Self>, String> {
        let settings = snapshot::settings()?;
        let pid = snapshot::foreground_pid(&settings)?;
        if pid == std::process::id() {
            return Err(FIELD.into());
        }
        if !macos::accessibility_trusted() {
            return Err(
                "Allow Haste in System Settings → Privacy & Security → Accessibility on your Mac."
                    .into(),
            );
        }
        let _reservation = control::reserve(pid).map_err(|e| e.message)?;
        let window = macos::frontmost_window(pid).map(|window| window.id);
        // Ask Chromium to expose its web tree before the first focus read.
        // Otherwise even a valid browser control can predate the page editor.
        if macos::process_name_for_pid(pid).is_some_and(|app| macos::chromium(&app)) {
            let app = macos::ax_application(pid).ok_or(FIELD)?;
            macos::ax_set_bool(&app, "AXManualAccessibility", true);
        }
        let Some(original) = macos::ax_focused_for_pid(pid).map_err(|_| FIELD)? else {
            return if snapshot::foreground_pid(&snapshot::settings()?)? == pid {
                Ok(None)
            } else {
                Err(CHANGED.into())
            };
        };
        if macos::ax_pid(&original) != Some(pid) {
            return Err(CHANGED.into());
        }
        // A negative result can release speech as a command. Only trust it
        // for the same responder in the same authorized app.
        let field = native::focused_with(&settings).map_err(|e| field_error(&e, FIELD))?;
        if snapshot::foreground_pid(&snapshot::settings()?)? != pid
            || macos::frontmost_window(pid).map(|current| current.id) != window
            || !macos::ax_focused_for_pid(pid)
                .is_ok_and(|ax| ax.is_some_and(|ax| original.same_element(&ax)))
        {
            return Err(CHANGED.into());
        }
        match field {
            Some(field) if field.pid == pid && Some(field.window_id) == window => {
                Ok(Some(Self { field, original }))
            }
            None if window.is_some() => Ok(None),
            _ => Err(CHANGED.into()),
        }
    }

    fn check_access(&self) -> Result<(), String> {
        // Also checks lock state, bundle exclusions and unreadable settings.
        if snapshot::foreground_pid(&snapshot::settings()?)? != self.field.pid {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn check_focus(&self) -> Result<(), String> {
        self.check_access()?;
        if !macos::ax_focused_for_pid(self.field.pid)
            .is_ok_and(|ax| ax.is_some_and(|ax| self.original.same_element(&ax)))
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn insert(&self, text: &str, cancel: &CancellationToken) -> Outcome {
        if cancel.is_cancelled() {
            return Outcome::Blocked("Dictation cancelled.".into());
        }
        // Never lock an application for the duration of speech or draft review.
        let Ok(_reservation) = control::reserve(self.field.pid) else {
            return Outcome::Blocked(BUSY.into());
        };
        if let Err(reason) = self.check_focus() {
            return Outcome::Blocked(reason);
        }
        // Native rechecks the draft before writing, checks cancellation after
        // this callback, and confirms the edit or the paste before success.
        let result = native::insert_checked(&self.field, text, cancel, |current| {
            // Two distinct controls can share a role, label and geometry.
            if !self.original.same_element(current) {
                return Err(Error::new(CHANGED));
            }
            self.check_access().map_err(Error::new)
        });
        match result {
            Ok(()) if self.check_focus().is_ok() => Outcome::Verified("Text inserted.".into()),
            Err(e) if control::code(&e.message) != "uncertain" => {
                Outcome::Blocked(field_error(&e, CHANGED).into())
            }
            _ => unknown(),
        }
    }
}

fn field_error(error: &Error, fallback: &'static str) -> &'static str {
    if error.message == clipboard::PERMISSION {
        clipboard::PERMISSION
    } else {
        fallback
    }
}

fn unknown() -> Outcome {
    Outcome::Unknown("Could not verify the edit. Check your Mac before dictating again.".into())
}

pub(super) async fn prepare() -> Result<Option<Target>, String> {
    let permit = WORKER.try_acquire().map_err(|_| BUSY)?;
    let (ready, prepared) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        if ready.is_closed() {
            return;
        }
        let destination = match Destination::capture() {
            Ok(Some(destination)) => destination,
            Ok(None) => {
                let _ = ready.send(Ok(None));
                return;
            }
            Err(reason) => {
                let _ = ready.send(Err(reason));
                return;
            }
        };
        let (target, edit) = oneshot::channel();
        if ready.send(Ok(Some(Target(target)))).is_err() {
            return;
        }
        // Expiry, cancellation or disconnect drops the sole sender and wakes the worker.
        if let Ok(edit) = edit.blocking_recv() {
            let outcome = destination.insert(&edit.text, &edit.cancel);
            drop(destination);
            drop(permit);
            let _ = edit.receipt.send(outcome);
        }
    });
    prepared.await.map_err(|_| FIELD)?
}

pub(super) async fn insert(target: Target, text: String) -> Outcome {
    if text.trim().is_empty() || !dictation::single_line(&text) {
        return Outcome::Blocked("Dictate one line of text without tabs or controls.".into());
    }
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    let (receipt, result) = oneshot::channel();
    // No formatting, model, command parsing or Paste Last history.
    let edit = Edit {
        text,
        cancel,
        receipt,
    };
    if target.0.send(edit).is_err() {
        return Outcome::Blocked(CHANGED.into());
    }
    result.await.unwrap_or_else(|_| unknown())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    #[test]
    fn submission_and_completion_characters_never_reach_the_editor() {
        for input in [
            "  ",
            "go\r",
            "git\t",
            "a\nb",
            "a\0b",
            "\u{1b}q",
            "go\u{2028}",
            "go\u{2029}",
        ] {
            let (sender, mut worker) = oneshot::channel();
            let outcome = insert(Target(sender), input.into()).now_or_never();
            assert!(matches!(outcome, Some(Outcome::Blocked(_))));
            assert!(matches!(
                worker.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            ));
        }
    }

    #[tokio::test]
    async fn a_lost_receipt_after_literal_dispatch_is_not_a_retryable_failure() {
        for text in ["Dictation test", "Pause Spotify", "What's running?"] {
            let (sender, worker) = oneshot::channel::<Edit>();
            let editor = async {
                let edit = worker.await.unwrap();
                assert_eq!(edit.text, text);
                assert!(!edit.cancel.is_cancelled());
                drop(edit.receipt);
            };
            let (outcome, ()) = tokio::join!(insert(Target(sender), text.into()), editor);
            assert!(matches!(outcome, Outcome::Unknown(_)));
        }
    }

    #[test]
    fn revocation_after_dispatch_cancels_a_pending_literal_edit() {
        let (sender, mut worker) = oneshot::channel();
        let text = "  Open Spotify comma new line  ";
        assert!(insert(Target(sender), text.into()).now_or_never().is_none());
        let edit = worker.try_recv().unwrap();
        assert_eq!(edit.text, text);
        assert!(edit.cancel.is_cancelled());
    }
}
