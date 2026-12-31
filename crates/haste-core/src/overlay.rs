//! Overlay surface: the floating holographic pill and the gliding agent cursor.
//! Both `ConsoleOverlay` (CLI / headless) and `haste-ui`'s Rune overlay
//! implement this trait.

use crate::storage::DevArtifacts;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsPage {
    General,
    Intelligence,
    History,
    Microphone,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PillState {
    Idle,
    Listening {
        locked: bool,
        command: bool,
        partial: String,
    },
    Thinking,
    Reply {
        text: String,
    },
    Answer {
        text: String,
    },
    Discover,
    ToolRunning {
        tool: String,
        activity: String,
    },
    NeedsApproval {
        action: String,
    },
    Done {
        summary: String,
        #[serde(skip_serializing_if = "DevArtifacts::is_empty")]
        artifacts: DevArtifacts,
    },
    Cancelled,
    Stuck {
        note: String,
    },
    Limit {
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        manage_usage_url: Option<String>,
    },
    Error {
        message: String,
    },
}

impl PillState {
    pub fn line(&self) -> String {
        match self {
            PillState::Idle => "idle".to_string(),
            PillState::Listening { locked, command, partial } => {
                let tag = match (*command, *locked) {
                    (true, true) => "command (locked)",
                    (true, false) => "command",
                    (false, true) => "listening (locked)",
                    (false, false) => "listening",
                };
                if partial.trim().is_empty() {
                    tag.to_string()
                } else {
                    format!("{tag}: {partial}")
                }
            }
            PillState::Thinking => "thinking…".to_string(),
            PillState::Reply { text } | PillState::Answer { text } => text.clone(),
            PillState::Discover => "Try “Split this window left”, “Pause Spotify”, “Open Haste Settings” or “Open GitHub in a new tab”.".into(),
            PillState::ToolRunning { activity, .. } => activity.clone(),
            PillState::NeedsApproval { action } => format!("needs approval: {action}"),
            PillState::Done { summary, .. } => format!("done: {summary}"),
            PillState::Cancelled => "cancelled".to_string(),
            PillState::Stuck { note } => format!("stuck: {note}"),
            PillState::Limit { reason, .. } => format!("stopped: {reason}"),
            PillState::Error { message } => format!("error: {message}"),
        }
    }
}

/// A snapshot of one live task. Use the ID from the displayed snapshot
/// when sending controls: a new approval invalidates older controls.
#[derive(Debug, Clone, Serialize)]
pub struct TaskView {
    pub id: u64,
    pub title: String,
    pub activity: String,
    pub approval: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    pub paused: bool,
    pub selected: bool,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub can_follow_up: bool,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub stopping: bool,
}

pub trait Overlay: Send + Sync {
    fn set(&self, state: PillState);
    fn tasks(&self, _tasks: Vec<TaskView>) {}
    /// A completed entry or dictation count is available in local storage.
    fn history_changed(&self) {}
    /// Request a Settings page without activating the app or waiting for a frame.
    fn open_settings(&self, _page: SettingsPage) -> crate::error::Result<()> {
        Err(crate::error::Error::new(
            "Haste Settings is only available in the desktop app.",
        ))
    }
    /// Audio-driven display update, independent of transcript delivery.
    fn set_level(&self, _level: crate::voice::VoiceLevel) {}
    /// Physical command holds only, including promotion from dictation.
    #[cfg(windows)]
    fn command_held(&self, _held: bool) {}
    /// The agent cursor glides along an eased arc to target pixel coordinates.
    fn cursor_to(&self, x: i64, y: i64);
    /// A click was delivered successfully. Movement alone never implies a click.
    fn cursor_click(&self, _x: i64, _y: i64) {}
}

/// CLI / headless overlay: one line per state change on stdout.
pub struct ConsoleOverlay {
    json: bool,
}

impl ConsoleOverlay {
    pub fn new(json: bool) -> Self {
        Self { json }
    }
}

impl Overlay for ConsoleOverlay {
    fn set(&self, state: PillState) {
        if self.json {
            let line = serde_json::json!({ "event": "pill", "pill": state });
            println!("{line}");
        } else {
            println!("[pill] {}", state.line());
        }
    }

    fn tasks(&self, tasks: Vec<TaskView>) {
        if self.json {
            println!(
                "{}",
                serde_json::json!({ "event": "tasks", "tasks": tasks })
            );
        }
    }

    fn cursor_to(&self, x: i64, y: i64) {
        if self.json {
            let line = serde_json::json!({ "event": "cursor", "x": x, "y": y });
            println!("{line}");
        } else {
            println!("[cursor] {x},{y}");
        }
    }
}
