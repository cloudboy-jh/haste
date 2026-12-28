//! Opt-in iPhone control. Only the desktop runtime starts a listener; previews
//! and snapshot renders never touch the network or read paired credentials.

mod command;
mod desktop;
mod dictation;
pub mod push;
mod server;
mod snapshot;

pub(crate) use snapshot::{app_icon, bundle_icon};

use crate::agent::model::ModelClient;
use crate::session::SessionCommand;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};
use tokio::sync::{mpsc, watch};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub enabled: bool,
    pub pairing: bool,
    pub code: Option<String>,
    pub device: Option<Device>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub model: String,
    pub last_seen: u64,
    pub connected: bool,
    pub expanded: bool,
    pub intelligence: bool,
    pub apps: bool,
    pub dictation: bool,
    pub profile: bool,
    pub activity: bool,
    pub file_names: bool,
    pub direct: bool,
    pub review_plans: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Enable,
    Disable,
    StartPairing,
    CancelPairing,
    Confirm(String),
    SetAccess(bool),
    SetIntelligence(bool),
    SetApps(bool),
    SetDictation(bool),
    SetProfile(bool),
    SetActivity(bool),
    SetFileNames(bool),
    SetDirect(bool),
    SetReviewPlans(bool),
    EnableReviewPlansWithPrerequisites,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Reply(String),
    Answer(String),
    Chat { text: String, aloud: bool },
    Discover(Vec<Example>),
    Card(String, Card),
    Verified(String),
    Blocked(String),
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Card {
    Apps,
    Displays,
    Tasks,
    Media { target: Option<String> },
    Window { target: String },
    Browser,
    Speakers(crate::actions::Speakers),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Example {
    group: &'static str,
    phrase: &'static str,
}

/// Strip titles, approval text and activity descriptions before crossing
/// from the desktop overlay into the remote runtime.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TaskInfo {
    id: u64,
    state: &'static str,
    selected: bool,
}

impl From<&crate::overlay::TaskView> for TaskInfo {
    fn from(task: &crate::overlay::TaskView) -> Self {
        Self {
            id: task.id,
            state: if task.approval.is_some() {
                "approval"
            } else if task.paused {
                "paused"
            } else {
                "running"
            },
            selected: task.selected,
        }
    }
}

pub fn start(
    tasks: watch::Receiver<Vec<TaskInfo>>,
    commands: mpsc::UnboundedSender<SessionCommand>,
    model: Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
    settings: Arc<RwLock<Settings>>,
) -> (mpsc::UnboundedSender<Control>, watch::Receiver<Status>) {
    let (controls, rx) = mpsc::unbounded_channel();
    let (state, updates) = watch::channel(Status::default());
    let desktop = desktop::Desktop {
        tasks,
        commands,
        model,
        settings,
    };
    tokio::spawn(server::run(rx, state, desktop));
    (controls, updates)
}
