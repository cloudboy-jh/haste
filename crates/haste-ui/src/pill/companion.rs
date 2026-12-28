//! The non-activating overlay remains the owner of session results and their
//! deadlines. Only the foreground companion presents them while it has focus.
use super::*;
use crate::settings::SettingsState;

pub(crate) struct Feedback {
    pub revision: u64,
    pub body: String,
    pub partial: bool,
    pub completion: bool,
    pub deadline: Option<Instant>,
    pub usage: bool,
    pub copied: Option<bool>,
}

impl PillOverlayState {
    pub(crate) fn handoff(&mut self, companion: Option<rune::AppHandle<SettingsState>>) {
        self.companion = companion;
        if self.companion.is_some() {
            if self.shown {
                self.shown = false;
                if let Some(handle) = &self.handle {
                    handle.hide();
                }
            }
            // Drop the floating host's input regions immediately, without
            // playing a second exit animation or losing the drag anchor.
            self.dragging = None;
            self.hovered = false;
            self.dismiss_watch = None;
            self.expanded = false;
            self.outgoing = None;
            self.outgoing_tasks.clear();
            self.content_key = "";
            self.motion.pill.settle(false);
            self.motion.drawer.settle(false);
            self.motion.matrix.settle(false);
            self.playback = Playback::default();
            if self.problem().is_some() && self.auto_hide_at.is_none() {
                self.reset_deadline();
            }
            if !self.expire(Instant::now()) {
                self.publish();
            }
        } else {
            self.expire(Instant::now());
            if self.has_reading()
                || self.has_dispatch()
                || matches!(self.state, PillState::NeedsApproval { .. })
            {
                self.expand(true);
            }
            self.sync_visibility();
        }
    }

    pub(super) fn publish(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        let Some(app) = &self.companion else { return };
        let body = match &self.state {
            PillState::Listening { .. } => self.live_words().map(str::to_owned),
            PillState::Answer { text } | PillState::Reply { text } => Some(text.clone()),
            PillState::Done { summary, .. } => Some(summary.clone()),
            PillState::Discover | PillState::Cancelled => Some(self.state.line()),
            _ => self.problem().map(str::to_owned),
        };
        let feedback = body.map(|body| Feedback {
            revision: self.revision,
            body,
            partial: matches!(self.state, PillState::Listening { .. }),
            completion: matches!(self.state, PillState::Done { .. } | PillState::Cancelled),
            deadline: self.auto_hide_at,
            usage: matches!(
                self.state,
                PillState::Limit {
                    manage_usage_url: Some(_),
                    ..
                }
            ),
            copied: None,
        });
        app.update_if(move |s, tx| {
            if !s.mercury.embedded || (feedback.is_none() && s.mercury.feedback.is_none()) {
                return false;
            }
            s.mercury.feedback = feedback;
            tx.request_poll();
            true
        });
    }

    pub(crate) fn dismiss_feedback(&mut self, revision: u64) {
        if self.revision == revision && !matches!(self.state, PillState::Listening { .. }) {
            self.auto_hide_at = None;
            self.set_pill_state(PillState::Idle);
            self.sync_visibility();
        }
    }

    pub(crate) fn manage_usage(&self, revision: u64) {
        if self.revision == revision {
            if let PillState::Limit {
                manage_usage_url: Some(url),
                ..
            } = &self.state
            {
                let _ = open_browser(url);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{view, UiActions, WINDOW_MIN_SIZE};

    #[test]
    fn handoff_hides_pins_and_speech_then_restores_only_live_content() {
        let app = rune::App::new_with(
            rune::AppSpec::without_init("Haste", WINDOW_MIN_SIZE, view),
            || {
                SettingsState::new(
                    Default::default(),
                    vec![],
                    UiActions {
                        dispatch: Arc::new(|_| unreachable!()),
                    },
                )
            },
        );
        let mut pill = PillOverlayState::new(true, PillCallbacks::default());
        pill.sync_visibility();
        pill.handoff(Some(app.handle()));
        assert!(!pill.shown && !pill.is_visible());
        pill.set_pill_state(PillState::Listening {
            locked: true,
            command: false,
            partial: "live".into(),
        });
        pill.set_pinned(false);
        assert!(!pill.shown && !pill.is_visible());
        pill.handoff(None);
        assert!(pill.shown && pill.live_words() == Some("live"));
        pill.handoff(Some(app.handle()));
        pill.set_pill_state(PillState::Reply {
            text: "first".into(),
        });
        let first = pill.revision;
        pill.set_pill_state(PillState::Reply {
            text: "second".into(),
        });
        pill.dismiss_feedback(first);
        assert!(matches!(pill.state, PillState::Reply { ref text } if text == "second"));
        pill.auto_hide_at = Some(Instant::now());
        pill.handoff(None);
        assert!(!pill.shown && !pill.is_visible());
        pill.set_pinned(true);
        pill.handoff(Some(app.handle()));
        pill.handoff(None);
        assert!(pill.shown && pill.idle_capsule());
    }
}
