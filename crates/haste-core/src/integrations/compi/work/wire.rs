//! Narrow, read-only v50 projections. In particular, skip launch arguments,
//! browser contents, tab labels, terminal titles and all transcript fields.

use super::{CompiClient, UNAVAILABLE};
use crate::integrations::compi::thread_model;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Deserialize)]
pub(super) struct Workspace {
    pub server_id: String,
    pub server_generation: String,
    pub revision: u64,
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
    pub first: Option<Box<Layout>>,
    pub second: Option<Box<Layout>>,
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
    #[serde(default, deserialize_with = "thread_model")]
    pub model: Option<String>,
    pub project: Option<Project>,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub activity: String,
    pub open: bool,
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
}

pub(super) async fn inspect(client: &mut CompiClient) -> Result<Listing, String> {
    let mut reports = Reports::default();
    let workspace = reports
        .request(client, "get_workspace", "workspace")
        .await?
        .workspace
        .ok_or(UNAVAILABLE)?;
    if workspace.server_id.is_empty() || workspace.server_generation.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    reports
        .request(client, "watch_program_status", "program_status_watching")
        .await?;
    let threads = reports
        .request(client, "list_threads", "threads")
        .await?
        .threads
        .ok_or(UNAVAILABLE)?;
    Ok(Listing {
        workspace,
        reports,
        threads,
    })
}

// A direct prompt is refused by Compi if the chat isn't running or ready.
// Neither attach to a dormant session nor fall back to handoff/steer/queue.
pub(super) async fn send(
    client: &mut CompiClient,
    chat: &str,
    text: &str,
) -> Result<String, String> {
    let prompt = json!({"type":"send_chat", "chat":chat, "delivery":"prompt", "text":text});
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
