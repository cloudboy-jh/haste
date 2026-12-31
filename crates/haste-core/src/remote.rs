//! Opt-in iPhone control. Only the profile owner starts a listener; previews
//! and snapshot renders never touch the network or read paired credentials.

#[cfg(target_os = "macos")]
pub(crate) mod bridge;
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
use std::sync::Arc;
#[cfg(windows)]
use std::sync::RwLock;
use tokio::sync::{mpsc, watch};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Status {
    pub enabled: bool,
    pub pairing: bool,
    pub code: Option<String>,
    pub device: Option<Device>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    #[serde(default)]
    pub agent_answers: bool,
    pub file_names: bool,
    pub direct: bool,
    pub review_plans: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    SetAgentAnswers(bool),
    SetFileNames(bool),
    SetDirect(bool),
    #[cfg(target_os = "macos")]
    SetReviewPlans(bool),
    #[cfg(target_os = "macos")]
    EnableReviewPlansWithPrerequisites,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Example {
    group: std::borrow::Cow<'static, str>,
    phrase: std::borrow::Cow<'static, str>,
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

pub(crate) fn start(
    #[cfg(windows)] settings: Arc<RwLock<Settings>>,
    #[cfg(target_os = "macos")] desktop: Arc<bridge::Desktop>,
) -> (mpsc::UnboundedSender<Control>, watch::Receiver<Status>) {
    let (controls, rx) = mpsc::unbounded_channel();
    let (state, updates) = watch::channel(Status::default());
    tokio::spawn(server::run(
        rx,
        state,
        #[cfg(windows)]
        settings,
        #[cfg(target_os = "macos")]
        desktop,
    ));
    (controls, updates)
}
