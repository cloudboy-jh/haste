//! Overlay surface: the floating holographic pill and the gliding agent cursor.
//! Both `ConsoleOverlay` (CLI / headless) and `haste-ui`'s Rune overlay
//! implement this trait.

use crate::storage::DevArtifacts;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PillState {
    Idle,
    Listening {
        locked: bool,
        partial: String,
    },
    Thinking,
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
            PillState::Listening { locked, partial } => {
                let tag = if *locked {
                    "listening (locked)"
                } else {
                    "listening"
                };
                if partial.trim().is_empty() {
                    tag.to_string()
                } else {
                    format!("{tag}: {partial}")
                }
            }
            PillState::Thinking => "thinking…".to_string(),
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
    pub paused: bool,
    pub selected: bool,
}

pub trait Overlay: Send + Sync {
    fn set(&self, state: PillState);
    fn tasks(&self, _tasks: Vec<TaskView>) {}
    /// Fast path for ~30 Hz microphone RMS level (`0.0..=1.0`) driving the
    /// holographic shimmer speed and ambient glow while listening.
    fn set_level(&self, _level: f32) {}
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
