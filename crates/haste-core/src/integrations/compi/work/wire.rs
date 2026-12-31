//! Narrow, read-only projections. In particular, skip launch arguments,
//! browser contents, tab labels, terminal titles and all transcript fields.

use super::{metadata, CompiClient, UNAVAILABLE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Deserialize)]
pub(super) struct Workspace {
    pub server_id: String,
    pub server_generation: String,
    pub sessions: Vec<Session>,
    pub surfaces: Vec<Surface>,
}

#[derive(Deserialize)]
pub(super) struct Session {
    pub tabs: Vec<Tab>,
}

#[derive(Deserialize)]
pub(super) struct Tab {
    pub layout: Layout,
    pub project: Option<Project>,
}

#[derive(Deserialize)]
pub(super) struct Layout {
    #[serde(rename = "type")]
    pub kind: String,
    pub surface_id: Option<String>,
    content: Option<Box<Content>>,
    view: Option<Box<View>>,
    pub first: Option<Box<Layout>>,
    pub second: Option<Box<Layout>>,
}

#[derive(Deserialize)]
struct View {
    content: Content,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Content {
    Chat {
        id: String,
        harness: Option<String>,
        environment: Environment,
        folder: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Environment {
    #[serde(rename = "type")]
    kind: String,
}

impl Layout {
    fn has_host_chat(&self, thread: &str, agent: &str) -> bool {
        let content = match self.kind.as_str() {
            "content" => self.content.as_deref(),
            "pane" => self.view.as_deref().map(|v| &v.content),
            "split" => {
                return [&self.first, &self.second]
                    .into_iter()
                    .flatten()
                    .any(|child| child.has_host_chat(thread, agent))
            }
            _ => None,
        };
        matches!(content, Some(Content::Chat { id, harness, environment, folder })
            if id == thread && harness.as_deref() == Some(agent) && environment.kind == "host"
               && std::path::Path::new(folder).is_absolute())
    }
}

impl Workspace {
    // Metadata deliberately omits paths. Confirm a local, open destination
    // independently before offering a follow-up, as on older daemons.
    pub(super) fn has_host_chat(&self, thread: &str, agent: &str) -> bool {
        self.sessions
            .iter()
            .flat_map(|s| &s.tabs)
            .any(|tab| tab.layout.has_host_chat(thread, agent))
    }
}

#[derive(Deserialize)]
pub(super) struct Surface {
    pub id: String,
    pub process_lifetime_id: String,
    pub status: String,
    pub attached: bool,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Project {
    pub root: String,
    pub environment: Value,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Worktree {
    pub repo: String,
    pub branch: String,
}

// Do not default missing identity fields to OMP or the host environment.
#[derive(Deserialize, Serialize)]
pub(super) struct Chat {
    pub id: String,
    pub harness: String,
    pub environment: Value,
    pub folder: String,
    pub session: Option<String>,
    pub worktree: Option<Worktree>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Thread {
    pub chat: Chat,
    pub title: Option<String>,
    pub model: Option<Model>,
    pub project: Option<Project>,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub activity: String,
    pub open: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Model {
    Id(String),
    Picker { value: String, name: Option<String> },
}

impl Model {
    pub(super) fn display(&self) -> Option<String> {
        match self {
            Self::Id(value) => super::model(value),
            Self::Picker { value, name } => name
                .as_deref()
                .and_then(super::session_title)
                .map(str::to_owned)
                .or_else(|| super::model(value)),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Record {
    pub id: Option<String>,
    pub app: Option<String>,
    pub state: String,
    pub kind: Option<String>,
    pub message: Option<String>,
}

#[derive(Deserialize)]
struct Status {
    chat_id: Option<String>,
    surface_id: Option<String>,
    process_lifetime_id: Option<String>,
    records: Vec<Record>,
}

#[derive(Deserialize)]
struct Frame {
    request_id: Option<u64>,
    #[serde(rename = "type")]
    kind: String,
    status: Option<Status>,
    workspace: Option<Workspace>,
    threads: Option<Vec<Thread>>,
}

#[derive(Default)]
pub(super) struct Reports {
    pub chats: HashMap<String, Vec<Record>>,
    pub panes: HashMap<String, (String, Vec<Record>)>,
}

impl Reports {
    // Records replace, not append to, the last report. Acknowledgement in
    // Compi sends an empty set. Continue consuming changes during list_threads.
    async fn request(
        &mut self,
        client: &mut CompiClient,
        op: &str,
        expected: &str,
    ) -> Result<Frame, String> {
        let reply = client
            .exchange(json!({"type": op}), |id, frame: Frame| {
                if let Some(request) = frame.request_id {
                    return (request == id).then_some(frame);
                }
                if let Some(status) = frame.status {
                    match frame.kind.as_str() {
                        "chat_program_status_changed" => {
                            self.chats.insert(status.chat_id?, status.records);
                        }
                        "program_status_changed" => {
                            self.panes.insert(
                                status.surface_id?,
                                (status.process_lifetime_id?, status.records),
                            );
                        }
                        _ => {}
                    }
                }
                None
            })
            .await
            .map_err(|_| UNAVAILABLE)?;
        if reply.kind != expected {
            return Err(UNAVAILABLE.into());
        }
        Ok(reply)
    }
}

pub(super) struct Listing {
    pub workspace: Workspace,
    pub reports: Reports,
    pub threads: Vec<Thread>,
    pub metadata: Option<Vec<metadata::Thread>>,
}

pub(super) async fn workspace(client: &mut CompiClient) -> Result<Workspace, String> {
    let workspace = Reports::default()
        .request(client, "get_workspace", "workspace")
        .await?
        .workspace
        .ok_or(UNAVAILABLE)?;
    if workspace.server_id.is_empty() || workspace.server_generation.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    Ok(workspace)
}

pub(super) async fn inspect(client: &mut CompiClient) -> Result<Listing, String> {
    let mut reports = Reports::default();
    let workspace = workspace(client).await?;
    // A v51 error is not permission to fall back to unguarded v50 writes.
    let metadata = if client.protocol_version >= 51 {
        Some(metadata::read(client, true).await?.0)
    } else {
        None
    };
    reports
        .request(client, "watch_program_status", "program_status_watching")
        .await?;
    let threads = if metadata.is_none() {
        reports
            .request(client, "list_threads", "threads")
            .await?
            .threads
            .ok_or(UNAVAILABLE)?
    } else {
        Vec::new()
    };
    Ok(Listing {
        workspace,
        reports,
        threads,
        metadata,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target<'a> {
    Legacy(&'a str),
    Thread {
        thread_id: &'a str,
        session_id: &'a str,
        reply_id: &'a str,
    },
    ReadOnly,
}

// A direct prompt is refused by Compi if the chat isn't running or ready.
// Neither attach to a dormant session nor fall back to handoff/steer/queue.
pub(super) async fn send(
    client: &mut CompiClient,
    target: Target<'_>,
    text: &str,
) -> Result<String, String> {
    let prompt = match target {
        Target::Legacy(chat) => {
            json!({"type":"send_chat", "chat":chat, "delivery":"prompt", "text":text})
        }
        Target::Thread {
            thread_id,
            session_id,
            reply_id,
        } => json!({
            "type":"send_thread_follow_up", "version":metadata::VERSION, "thread_id":thread_id,
            "session_id":session_id, "reply_id":reply_id, "text":text
        }),
        Target::ReadOnly => return Err(super::STALE.into()),
    };
    let exchange = client.exchange(prompt, |id, frame: Frame| {
        (frame.request_id == Some(id)).then_some(frame)
    });
    match tokio::time::timeout(super::DEADLINE, exchange).await {
        Ok(Ok(reply)) if reply.kind == "chat_accepted" => Ok("Follow-up accepted by Compi.".into()),
        Ok(Ok(reply)) if reply.kind == "error" => {
            Err("Compi declined the follow-up. Check the session in Compi.".into())
        }
        _ => Err(
            "unknown: No confirmation from Compi. Check the session before sending again.".into(),
        ),
    }
}
