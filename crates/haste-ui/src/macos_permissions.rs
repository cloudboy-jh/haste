//! Observe consent without asking for it. One session channel survives every
//! replacement of the native event tap, including a launch without AX access.
use super::{attach_hotkeys, Desktop};
use crate::pill::Permission;
use haste_core::hotkey::{HotkeyEvent, Hotkeys};
use haste_core::platform::macos::{self, MicrophoneStatus};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Permissions {
    accessibility: bool,
    microphone: MicrophoneStatus,
    screen: bool,
}

impl Permissions {
    fn read() -> Self {
        Self {
            accessibility: macos::accessibility_trusted(),
            microphone: macos::microphone_status(),
            screen: macos::screen_recording_trusted(),
        }
    }

    fn repair(self) -> Option<Permission> {
        if self.microphone.denied() {
            Some(Permission::Microphone)
        } else if !self.accessibility {
            Some(Permission::Accessibility)
        } else {
            None
        }
    }
}

struct Shortcuts {
    slot: Arc<Mutex<Option<Hotkeys>>>,
    input: Option<UnboundedReceiver<HotkeyEvent>>,
    session: UnboundedSender<HotkeyEvent>,
    retry_at: Option<Instant>,
}

impl Shortcuts {
    fn detach(&mut self) {
        self.retry_at = None;
        if self.input.take().is_some() {
            // Ignore queued events from the old tap. In particular, its
            // missing key-up must not strand a recording or submit it.
            let listener = self.slot.lock().unwrap().take();
            let _ = self.session.send(HotkeyEvent::Unavailable);
            drop(listener);
        }
    }

    fn refresh(
        &mut self,
        trusted: bool,
        now: Instant,
        attach: impl FnOnce(&Mutex<Option<Hotkeys>>) -> Option<UnboundedReceiver<HotkeyEvent>>,
    ) {
        if !trusted {
            self.detach();
        } else if self.input.is_none() && self.retry_at.is_none_or(|at| now >= at) {
            self.input = attach(&self.slot);
            // AX can report trusted before macOS will create an event tap.
            // Keep retrying, but don't create a thread on every consent poll.
            self.retry_at = self.input.is_none().then(|| now + Duration::from_secs(2));
        }
    }
}

async fn next(input: &mut Option<UnboundedReceiver<HotkeyEvent>>) -> Option<HotkeyEvent> {
    match input {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

pub(super) fn watch(desktop: &Desktop, session: UnboundedSender<HotkeyEvent>) {
    let app = desktop.app.clone();
    let pill = desktop.pill.clone();
    let settings = desktop.settings.clone();
    let mut shortcuts = Shortcuts {
        slot: desktop.hotkeys.clone(),
        input: None,
        session,
        retry_at: None,
    };
    tokio::spawn(async move {
        let mut last: Option<Permissions> = None;
        let mut poll = tokio::time::interval(Duration::from_millis(700));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = shortcuts.session.closed() => break,
                _ = poll.tick() => {
                    let current = Permissions::read();
                    if last != Some(current) {
                        let repair = current.repair();
                        if last.and_then(Permissions::repair) != repair {
                            pill.update(move |s, _| s.set_permission(repair));
                        }
                        app.update(move |s, _| {
                            s.permission_rev = s.permission_rev.wrapping_add(1);
                            if !current.accessibility {
                                s.hotkey_error = Some("Allow Accessibility to use global shortcuts.".into());
                            }
                            s.sync_tray();
                        });
                        last = Some(current);
                    }
                    shortcuts.refresh(current.accessibility, Instant::now(), |slot| {
                        attach_hotkeys(slot, &settings, &app)
                    });
                }
                event = next(&mut shortcuts.input) => {
                    if let Some(event) = event {
                        if shortcuts.session.send(event).is_err() {
                            break;
                        }
                    } else {
                        shortcuts.detach();
                    }
                }
            }
        }
        shortcuts.detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn repair_prioritizes_audio_and_never_requires_screen_or_unrequested_audio() {
        let mut permissions = Permissions {
            accessibility: false,
            microphone: MicrophoneStatus::Denied,
            screen: false,
        };
        assert_eq!(permissions.repair(), Some(Permission::Microphone));
        permissions.microphone = MicrophoneStatus::Authorized;
        assert_eq!(permissions.repair(), Some(Permission::Accessibility));
        permissions.accessibility = true;
        for status in [MicrophoneStatus::Denied, MicrophoneStatus::Restricted] {
            permissions.microphone = status;
            assert_eq!(permissions.repair(), Some(Permission::Microphone));
        }
        for status in [
            MicrophoneStatus::NotDetermined,
            MicrophoneStatus::Authorized,
        ] {
            permissions.microphone = status;
            assert_eq!(permissions.repair(), None);
        }
    }

    #[test]
    fn shortcuts_retry_after_grant_and_discard_stale_input_across_revocation() {
        let (session, mut events) = unbounded_channel();
        let mut shortcuts = Shortcuts {
            slot: Arc::default(),
            input: None,
            session,
            retry_at: None,
        };
        let now = Instant::now();
        shortcuts.refresh(false, now, |_| panic!("no tap before grant"));
        assert!(events.try_recv().is_err());
        shortcuts.refresh(true, now, |_| None);
        let later = now + Duration::from_secs(3);
        let (old, rx) = unbounded_channel();
        shortcuts.refresh(true, later, |_| Some(rx));
        old.send(HotkeyEvent::PasteLast).unwrap();
        shortcuts.refresh(true, later, |_| panic!("do not replace a live tap"));
        shortcuts.refresh(false, later, |_| panic!("tap during revocation"));
        shortcuts.refresh(false, later, |_| panic!("tap during revocation"));
        assert!(old.is_closed());
        assert_eq!(events.try_recv(), Ok(HotkeyEvent::Unavailable));
        assert!(events.try_recv().is_err());
        let (new, rx) = unbounded_channel();
        shortcuts.refresh(true, later, |_| Some(rx));
        new.send(HotkeyEvent::Kill).unwrap();
        assert_eq!(
            shortcuts.input.as_mut().unwrap().try_recv(),
            Ok(HotkeyEvent::Kill)
        );
    }
}
