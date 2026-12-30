//! Opt-in iPhone control. Only the profile owner starts a listener; previews
//! and snapshot renders never touch the network or read paired credentials.

#[cfg(target_os = "macos")]
mod command;
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(target_os = "macos")]
mod dictation;
#[cfg(target_os = "macos")]
pub mod push;
mod server;
#[cfg(target_os = "macos")]
mod snapshot;

#[cfg(target_os = "macos")]
pub(crate) use snapshot::{app_icon, bundle_icon};

#[cfg(target_os = "macos")]
use crate::agent::model::ModelClient;
#[cfg(target_os = "macos")]
use crate::session::SessionCommand;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};
use tokio::sync::{mpsc, watch};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub struct Status {
    pub enabled: bool,
    pub pairing: bool,
    pub code: Option<String>,
    pub device: Option<Device>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub struct Device {
    pub name: String,
    pub model: String,
    pub last_seen: u64,
    pub connected: bool,
    #[cfg(windows)]
    pub uptime: bool,
    #[cfg(windows)]
    pub system_info: bool,
    #[cfg(windows)]
    pub media: bool,
    #[cfg(windows)]
    pub omp_replies: bool,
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
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub enum Control {
    Enable,
    Disable,
    StartPairing,
    CancelPairing,
    Confirm(String),
    #[cfg(windows)]
    SetUptime(bool),
    #[cfg(windows)]
    SetSystemInfo(bool),
    #[cfg(windows)]
    SetMedia(bool),
    #[cfg(windows)]
    SetOmpReplies(bool),
    #[cfg(target_os = "macos")]
    SetAccess(bool),
    #[cfg(target_os = "macos")]
    SetIntelligence(bool),
    #[cfg(target_os = "macos")]
    SetApps(bool),
    #[cfg(target_os = "macos")]
    SetDictation(bool),
    #[cfg(target_os = "macos")]
    SetProfile(bool),
    SetActivity(bool),
    SetFileNames(bool),
    SetDirect(bool),
    #[cfg(target_os = "macos")]
    SetReviewPlans(bool),
    #[cfg(target_os = "macos")]
    EnableReviewPlansWithPrerequisites,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    #[cfg(target_os = "macos")]
    Reply(String),
    #[cfg(target_os = "macos")]
    Answer(String),
    #[cfg(target_os = "macos")]
    Chat {
        text: String,
        aloud: bool,
    },
    #[cfg(target_os = "macos")]
    Discover(Vec<Example>),
    #[cfg(target_os = "macos")]
    Card(String, Card),
    Verified(String),
    Blocked(String),
    Unknown(String),
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Example {
    group: &'static str,
    phrase: &'static str,
}

#[cfg(target_os = "macos")]
/// Strip titles, approval text and activity descriptions before crossing
/// from the desktop overlay into the remote runtime.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TaskInfo {
    id: u64,
    state: &'static str,
    selected: bool,
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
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

#[cfg(windows)]
pub fn start(
    settings: Arc<RwLock<Settings>>,
) -> (mpsc::UnboundedSender<Control>, watch::Receiver<Status>) {
    let (controls, rx) = mpsc::unbounded_channel();
    let (state, updates) = watch::channel(Status::default());
    tokio::spawn(server::run(rx, state, settings));
    (controls, updates)
}
