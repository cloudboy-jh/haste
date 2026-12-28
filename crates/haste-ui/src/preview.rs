//! Private runner pipe for live restarts and optional manual UI previews.

use crate::cursor::{self, CursorOverlayState};
use crate::settings::SettingsState;
use haste_core::auth::chatgpt::MANAGE_USAGE_URL;
use haste_core::overlay::{Overlay, PillState, TaskView};
use haste_core::storage::DevArtifacts;
use haste_core::voice::VoiceLevel;
use rune::{AppHandle, OverlayHandle};
use std::io::{self, BufRead};
use std::sync::Arc;
use tokio::sync::mpsc;

/// The runner owns one sender. Each live operation holds another until its
/// side effects are complete. Closing the last sender commits a reload, so
/// a new operation can never start between the idle check and Rune quitting.
pub(crate) fn watch(
    app: AppHandle<SettingsState>,
    activity: mpsc::Sender<()>,
    mut drained: mpsc::Receiver<()>,
) {
    let on_idle = app.clone();
    tokio::spawn(async move {
        drained.recv().await;
        on_idle.quit();
    });
    std::thread::Builder::new()
        .name("haste-dev".into())
        .spawn(move || {
            let mut owner = Some(activity);
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == "reload" {
                    owner.take();
                }
            }
            // Explicit --stop or runner termination, not an automatic reload.
            app.quit();
        })
        .expect("spawn dev runner controls");
}

// One vowel-shaped spectrum for the UI-only preview and reference renders.
pub(crate) fn example_level(amplitude: f32) -> VoiceLevel {
    let bands = [
        28, 46, 71, 135, 216, 168, 96, 63, 86, 136, 189, 255, 216, 138, 82, 51, 76, 120, 166, 194,
        130, 83, 65, 92, 72, 53, 27,
    ];
    VoiceLevel {
        amplitude,
        bands: bands.map(|v| (v as f32 * amplitude.sqrt()) as u8),
    }
}

pub(crate) fn example_tasks(state: &PillState) -> Vec<TaskView> {
    let (title, activity, approval) = match state {
        PillState::NeedsApproval { action } => (
            if action.starts_with("Plan: ") {
                "Restore split panes?"
            } else {
                "Review request"
            },
            "Needs approval",
            Some(action.clone()),
        ),
        PillState::ToolRunning { activity, .. } => ("Restore split panes", activity.as_str(), None),
        _ => return Vec::new(),
    };
    vec![TaskView {
        id: 1,
        title: title.into(),
        activity: activity.into(),
        approval,
        choices: vec![],
        paused: false,
        selected: true,
        #[cfg(any(windows, target_os = "macos"))]
        can_follow_up: false,
        #[cfg(any(windows, target_os = "macos"))]
        stopping: false,
    }]
}

pub(crate) fn example_reply() -> PillState {
    PillState::Reply {
        text: "Hey, I’m here.".into(),
    }
}

pub(crate) fn example_answer() -> PillState {
    PillState::Answer {
        text: "HTTP 429 means the server is asking you to slow down.\n\n\
               Check the Retry-After header first. If it says 60, wait a minute before trying again. \
               If it’s missing, increase the delay between retries and add a little randomness \
               so clients don’t all retry at once.\n\n\
               In Chrome, open the Network panel and look for repeated requests to the same URL. \
               A polling loop or a retry on every render can use up a rate limit quickly."
            .into(),
    }
}

// Construct only the selected example. Idle ends the cycle so the first press
// always gives visible feedback, even with an unpinned pill.
const PILLS: &[fn() -> PillState] = &[
    || PillState::Listening {
        locked: false,
        command: false,
        partial: "Check the checkout page".into(),
    },
    || PillState::Listening {
        locked: true,
        command: true,
        partial: String::new(),
    },
    || PillState::Thinking,
    || {
        PillState::NeedsApproval {
        action: "Plan: Save each pane’s size and folder, reopen the layout, then test it locally. No push.".into(),
    }
    },
    || PillState::ToolRunning {
        tool: "compi".into(),
        activity: "12 tests passed · Checking folders".into(),
    },
    || PillState::NeedsApproval {
        action: "Submit the test order?".into(),
    },
    || PillState::Done {
        summary: "Found a checkout error".into(),
        artifacts: DevArtifacts {
            console_errors: vec!["POST /api/checkout returned 500".into()],
            ..Default::default()
        },
    },
    || PillState::Cancelled,
    || PillState::Stuck {
        note: "Sign in to the test store to continue".into(),
    },
    || PillState::Limit {
        reason: "ChatGPT usage limit reached".into(),
        manage_usage_url: Some(MANAGE_USAGE_URL.into()),
    },
    || PillState::Error {
        message: "Lost connection to Chrome".into(),
    },
    example_reply,
    example_answer,
    || PillState::Discover,
    || PillState::Idle,
];

pub(crate) fn start(
    app: AppHandle<SettingsState>,
    overlay: Arc<dyn Overlay>,
    cursor: OverlayHandle<CursorOverlayState>,
) {
    std::thread::Builder::new()
        .name("haste-preview".into())
        .spawn(move || {
            let mut next = 0;
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                match line.trim() {
                    "p" => {
                        let state = PILLS[next]();
                        next = (next + 1) % PILLS.len();
                        let level = match state {
                            PillState::Listening { locked: false, .. } => 0.78,
                            PillState::Listening { locked: true, .. } => 0.46,
                            _ => 0.0,
                        };
                        eprintln!("haste-dev: pill: {}", state.line());
                        overlay.set(state);
                        overlay.set_level(example_level(level));
                    }
                    "c" => cursor::preview(&cursor),
                    "t" => app.update(|s, _| s.toggle_tray()),
                    "x" => app.close(),
                    command @ ("s" | "o" | "home") => {
                        let complete = command != "o";
                        let home = command == "home";
                        app.update(move |s, _| {
                            s.settings.first_run_complete = complete;
                            s.navigate(if home {
                                crate::settings::Tab::Home
                            } else {
                                crate::settings::Tab::General
                            });
                        });
                        app.set_dock_icon(true);
                        app.show();
                    }
                    "q" => break,
                    _ => {}
                }
            }
            // The runner owns the pipe. EOF also covers a terminated runner.
            app.quit();
        })
        .expect("spawn preview controls");
}
