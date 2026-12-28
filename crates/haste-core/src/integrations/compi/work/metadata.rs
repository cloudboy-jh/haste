//! Compi's read-only thread snapshot. Display fields never select a reply target.
use super::wire::{Target, Workspace};
use super::{
    digest, harness, model, permitted, scope, session_title, ApprovalPolicy, CompiClient, Evidence,
    Item, Settings, STALE, UNAVAILABLE,
};
use crate::daemon::feed::{Changes, FileActivity};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::fmt::Write;

pub(super) const VERSION: u32 = 1;

#[derive(Deserialize)]
struct Frame {
    request_id: Option<u64>,
    #[serde(rename = "type")]
    kind: String,
    version: Option<u32>,
    threads: Option<Vec<Thread>>,
}

pub(super) async fn read(client: &mut CompiClient) -> Result<Vec<Thread>, String> {
    let reply = client
        .exchange(
            json!({"type":"read_thread_metadata", "version":VERSION, "include_files":true}),
            |id, frame: Frame| (frame.request_id == Some(id)).then_some(frame),
        )
        .await
        .map_err(|_| UNAVAILABLE)?;
    if reply.kind != "thread_metadata" || reply.version != Some(VERSION) {
        return Err(UNAVAILABLE.into());
    }
    reply.threads.ok_or_else(|| UNAVAILABLE.into())
}

#[derive(Deserialize)]
pub(super) struct Thread {
    thread_id: String,
    session_id: Option<String>,
    title_source: String,
    title: Option<String>,
    project: Option<String>,
    branch: Option<String>,
    worktree: bool,
    harness: String,
    model_id: Option<String>,
    model_name: Option<String>,
    created_ms: u64,
    updated_ms: u64,
    state: String,
    turn: Option<Turn>,
    decision: Option<String>,
    follow_up_available: bool,
    reply_id: Option<String>,
    evidence: Report,
}

#[derive(Deserialize)]
struct Turn {
    id: String,
    ended_ms: Option<u64>,
    outcome: Option<String>,
}

#[derive(Deserialize)]
struct Report {
    action: Option<String>,
    workers: Option<Workers>,
    changes: Option<Edits>,
    tests: Option<Tests>,
    #[serde(default)]
    files: Vec<FileActivity>,
    #[serde(default)]
    more_files: bool,
}

#[derive(Deserialize)]
struct Workers {
    running: u32,
    completed: u32,
    failed: u32,
    stopped: u32,
}

#[derive(Deserialize)]
struct Edits {
    files: u32,
    additions: Option<u64>,
    deletions: Option<u64>,
}

#[derive(Deserialize)]
struct Tests {
    passed: u64,
    failed: u64,
    ignored: u64,
}

impl Thread {
    fn status(&self) -> (&'static str, &'static str) {
        match self.state.as_str() {
            "starting" => ("working", "Starting the agent"),
            "working" => (
                "working",
                match self.evidence.action.as_deref() {
                    Some("reading") => "Reading files",
                    Some("searching") => "Searching",
                    Some("editing") => "Editing files",
                    Some("running_command") => "Running a command",
                    Some("running_tests") => "Running tests",
                    Some("fetching") => "Fetching data",
                    Some("delegating") => "Starting workers",
                    Some("waiting_for_workers") => "Waiting for workers",
                    Some("responding") => "Writing a reply",
                    _ => "Working in Compi",
                },
            ),
            "waiting" => (
                "waiting",
                match self.decision.as_deref() {
                    Some("question") => "Answer a question in Compi",
                    Some("permission") => "Review permission in Compi",
                    Some("sign_in") => "Sign in through Compi",
                    _ => "Review in Compi",
                },
            ),
            "failed" => ("failed", "Check the error in Compi"),
            "idle" => match self.turn.as_ref() {
                None => ("idle", "No active turn"),
                Some(t) => match (t.ended_ms, t.outcome.as_deref()) {
                    (Some(_), Some("ended")) => ("finished", "Turn ended"),
                    (Some(_), Some("cancelled")) => ("cancelled", "Turn cancelled"),
                    (Some(_), Some("failed")) => ("failed", "Turn failed"),
                    (_, Some("interrupted")) => ("unknown", "Turn interrupted"),
                    _ => ("unknown", "Check the outcome in Compi"),
                },
            },
            _ => ("unknown", "Check the session in Compi"),
        }
    }

    fn target(&self, workspace: &Workspace, policy: &Settings, state: &str) -> Target<'_> {
        let (Some(session_id), Some(reply_id)) = (&self.session_id, &self.reply_id) else {
            return Target::ReadOnly;
        };
        let opaque =
            |s: &str| !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| b.is_ascii_graphic());
        if !self.follow_up_available
            || self.state != "idle"
            || self.decision.is_some()
            || !matches!(state, "idle" | "finished")
            || policy.approval_policy == ApprovalPolicy::Strict
            || self.created_ms == 0
            || self.updated_ms == 0
            || !opaque(session_id)
            || !opaque(reply_id)
            || !workspace.has_host_chat(&self.thread_id, &self.harness)
        {
            return Target::ReadOnly;
        }
        Target::Thread {
            thread_id: &self.thread_id,
            session_id,
            reply_id,
        }
    }

    fn describe(&self, state: &str, heading: &str) -> (String, Option<Evidence>) {
        let mut detail = heading.to_owned();
        if let Some(branch) = self.branch.as_deref().filter(|b| {
            b.len() <= 96
                && !b.starts_with("compi/")
                && b.split('/').all(|s| {
                    !matches!(s, "." | "..")
                        && session_title(s).is_some()
                        && s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
                })
        }) {
            let _ = write!(detail, "\nBranch: {branch}");
        } else if self.worktree {
            detail.push_str("\nSeparate worktree");
        }
        let mut evidence = if state == "working" || state == "unknown" {
            let step = match (state, self.evidence.action.as_deref()) {
                ("working", Some("editing")) => "Editing",
                ("working", Some("running_tests")) => "Testing",
                _ => heading,
            };
            Some(Evidence {
                steps: vec![step.into()],
                passed: None,
                failed: None,
                artifact: None,
                changes: None,
                files: Vec::new(),
                more_files: false,
            })
        } else {
            Evidence::status(state)
        };
        let Some(report) = evidence.as_mut() else {
            return (detail, evidence);
        };
        let mut files = self.evidence.files.iter().filter(|file| file.valid());
        report.files = files.by_ref().take(24).cloned().collect();
        report.more_files =
            !report.files.is_empty() && (self.evidence.more_files || files.next().is_some());
        // Counts are not worker identities. Never synthesize runs or subscribe
        // to completion notifications from aggregate numbers.
        if let Some(w) = &self.evidence.workers {
            let mut separator = "\nWorkers: ";
            for (count, label) in [
                (w.running, "running"),
                (w.completed, "finished"),
                (w.failed, "failed"),
                (w.stopped, "stopped"),
            ] {
                if count > 0 {
                    let _ = write!(detail, "{separator}{count} {label}");
                    separator = ", ";
                }
            }
        }
        if let Some(t) = &self.evidence.tests {
            if t.passed <= 1_000_000 && t.failed <= 1_000_000 {
                report.passed = Some(t.passed as u32);
                report.failed = Some(t.failed as u32);
            }
            if t.ignored > 0 {
                let _ = write!(detail, "\nTests ignored: {}", t.ignored);
            }
        }
        if let Some(c) = &self.evidence.changes {
            report.changes = c.additions.zip(c.deletions).and_then(|(added, removed)| {
                Some(Changes {
                    files: c.files,
                    added: added.try_into().ok()?,
                    removed: removed.try_into().ok()?,
                })
            });
            if report.changes.is_none() {
                let _ = write!(detail, "\nFiles edited: {}", c.files);
            }
        }
        (detail, evidence)
    }
}

pub(super) fn project<'a>(
    rows: &'a [Thread],
    workspace: &Workspace,
    endpoint: &str,
    policy: &Settings,
    mut visit: impl FnMut(Item, Target<'a>),
) -> Result<(), String> {
    let prefix = scope(endpoint);
    let mut native = HashSet::new();
    let mut sessions = HashSet::new();
    for row in rows.iter().filter(|r| r.state != "closed") {
        if row.thread_id.is_empty() || !native.insert(&row.thread_id) {
            return Err(STALE.into());
        }
        let Some(agent) = harness(&row.harness) else {
            continue;
        };
        if !permitted(&row.harness, policy) {
            continue;
        }
        if let Some(session) = &row.session_id {
            if !sessions.insert((agent, session)) {
                return Err(STALE.into());
            }
        }
        let (state, heading) = row.status();
        let target = row.target(workspace, policy, state);
        let actionable = target != Target::ReadOnly;
        let key = digest((
            endpoint,
            &workspace.server_id,
            &row.thread_id,
            row.created_ms,
            &row.harness,
            &row.session_id,
        ));
        let id = format!("{prefix}{key}");
        // A rename, model label or a worker update cannot replace a decision.
        let revision = digest((
            &id,
            &workspace.server_generation,
            row.turn.as_ref().map(|t| &t.id),
            state,
            &row.decision,
            &row.reply_id,
            actionable,
        ));
        let project = row.project.as_deref().and_then(session_title);
        let title = row
            .title
            .as_deref()
            .filter(|_| matches!(row.title_source.as_str(), "user" | "harness" | "generated"))
            .and_then(session_title)
            .map(str::to_owned)
            .unwrap_or_else(|| match project {
                Some(name) => format!("{name} · {agent}"),
                None => format!("{agent} session"),
            });
        let (detail, evidence) = row.describe(state, heading);
        visit(
            Item {
                id,
                revision,
                title,
                source: "Compi".into(),
                harness: agent.into(),
                model: row
                    .model_name
                    .as_deref()
                    .and_then(session_title)
                    .map(str::to_owned)
                    .or_else(|| row.model_id.as_deref().and_then(model)),
                project: project.map(str::to_owned),
                state: state.into(),
                detail,
                updated_ms: row.updated_ms,
                workers: Vec::new(),
                evidence,
                action: actionable.then(|| "follow_up".into()),
                choices: Vec::new(),
            },
            target,
        );
    }
    Ok(())
}
