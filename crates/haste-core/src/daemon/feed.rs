//! One latest-value stream for visible Activity views. Only live adapters can
//! offer a reply. Receipts and process discovery are never reply targets.
use super::omp;
use super::{inventory, journal, Message, Record, Request, State, OWNER};
use crate::integrations::compi::work;
use crate::storage::ApprovalPolicy;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

// Only for names identified as session metadata by the source, never a
// first-prompt fallback. Reject the whole label rather than redacting fragments.
pub(crate) fn session_title(text: &str) -> Option<&str> {
    let title = text.trim();
    if title.is_empty()
        || title.len() > 180
        || title.contains(['/', '\\', '=', '@', ':', '`'])
        || (title.len() >= 6 && title.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        || title.contains("www.")
        || title.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || title.split_whitespace().any(|word| {
            word.len() > 48
                || ["sk-", "ghp_", "github_pat_", "xoxb-"]
                    .into_iter()
                    .any(|prefix| word.starts_with(prefix))
                || word.eq_ignore_ascii_case("bearer")
        })
    {
        return None;
    }
    Some(title)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Feed {
    pub machine: String,
    pub items: Vec<Item>,
    /// Before Activity cleanup. Only the authorized phone projection includes
    /// these receipts; they never confer reply or notification authority.
    #[serde(skip)]
    pub history: Vec<Item>,
    pub sources: Vec<String>,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Item {
    pub id: String,
    pub revision: String,
    pub title: String,
    pub source: String,
    pub harness: String,
    pub model: Option<String>,
    pub project: Option<String>,
    pub state: String,
    pub detail: String,
    pub updated_ms: u64,
    pub workers: Vec<Worker>,
    pub evidence: Option<Evidence>,
    pub action: Option<String>,
    pub choices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Worker {
    /// Opaque run identity for local watches. Names may repeat or change.
    #[serde(default, skip_serializing)]
    pub run: Option<String>,
    pub name: String,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub state: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Changes {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

/// A display label, never a path, link, or instruction to open a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct FileActivity {
    pub name: String,
    pub edited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
}

impl FileActivity {
    pub(crate) fn valid(&self) -> bool {
        let name = &self.name;
        if !(1..=96).contains(&name.len())
            || name.trim() != name
            || name.starts_with('.')
            || name.contains("..")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
        {
            return false;
        }
        let name = name.to_ascii_lowercase();
        !matches!(name.as_str(), "key" | "passwd" | "shadow")
            && !matches!(
                name.rsplit('.').next(),
                Some("env" | "pem" | "key" | "p12" | "pfx" | "jks" | "keychain" | "kdbx")
            )
            && ![
                "credential",
                "secret",
                "password",
                "token",
                "private",
                "id_rsa",
                "id_dsa",
                "id_ecdsa",
                "id_ed25519",
                "sk-",
                "ghp_",
                "github_pat_",
                "xoxb-",
                ".env",
            ]
            .iter()
            .any(|s| name.contains(s))
            && matches!(
                (self.edited, self.added, self.removed),
                (_, None, None) | (true, Some(0..=1_000_000), Some(0..=1_000_000))
            )
    }
}

/// The last one to four observed milestones, including the current one.
/// Counts are reported results, never inferred from a successful turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Evidence {
    pub steps: Vec<String>,
    pub passed: Option<u32>,
    pub failed: Option<u32>,
    pub artifact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Changes>,
    // Desktop only by default. The paired phone projection has a separate
    // grant and byte budget. Don't emit names in CLI, History or alerts.
    #[serde(default, skip_serializing)]
    pub files: Vec<FileActivity>,
    #[serde(default, skip_serializing)]
    pub more_files: bool,
}

impl Evidence {
    pub(crate) fn status(state: &str) -> Option<Self> {
        let step = match state {
            "working" => "Working",
            "waiting" => "Waiting",
            "finished" => "Finished",
            "failed" => "Failed",
            "cancelled" => "Stopped",
            _ => return None,
        };
        Some(Self {
            steps: vec![step.into()],
            passed: None,
            failed: None,
            artifact: None,
            changes: None,
            files: Vec::new(),
            more_files: false,
        })
    }
}

/// Accept only the literal GitHub pull-request route. Don't normalize an
/// untrusted URL (userinfo, escapes, traversal, redirects or tracking fields).
pub fn valid_artifact(url: &str) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let mut parts = path.split('/');
    let (Some(owner), Some(repo), Some("pull"), Some(number), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    (1..=39).contains(&owner.len())
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && !owner.contains("--")
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && (1..=100).contains(&repo.len())
        && !matches!(repo, "." | "..")
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && (1..=10).contains(&number.len())
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
}

impl From<Record> for Item {
    fn from(row: Record) -> Self {
        let title = match row.kind.as_str() {
            "open" => "Open app",
            "minimize" => "Minimize window",
            "speakers" if cfg!(windows) => "PC volume",
            "speakers" => "Mac volume",
            "direct_work" => "Session request",
            "multiple" => "Multiple actions",
            "command" => "iPhone request",
            "account" => "Account access",
            "repositories" => "Repository changes",
            "software" => "Software setup",
            "apps" => "Check running apps",
            "displays" => "Check displays",
            "system" => "Check system status",
            "playback" => "Check playback",
            "paused_playback" => "Pause playback",
            "blank_tab" => "Open a background tab",
            "media_control" => "Control playback",
            "arrange_window" => "Arrange a window",
            "browser" => "Browser request",
            _ => "Desktop task",
        };
        let (state, detail) = match row.state.as_str() {
            "approval" => (
                "waiting",
                if cfg!(windows) {
                    "Needs approval on your PC"
                } else {
                    "Needs approval on your Mac"
                },
            ),
            "paused" => (
                "waiting",
                if cfg!(windows) {
                    "Paused on your PC"
                } else {
                    "Paused on your Mac"
                },
            ),
            "question" => ("finished", "Request ended · More detail needed"),
            "requested" => ("working", "Requested"),
            "running" => ("working", "In progress"),
            "verified" if row.kind == "blank_tab" => ("finished", "Opened one inactive tab"),
            "verified" if row.kind == "paused_playback" => ("finished", "Playback paused"),
            "verified" => ("finished", "Verified"),
            "completed" => (
                "finished",
                if cfg!(windows) {
                    "Review the result on your PC"
                } else {
                    "Review the result on your Mac"
                },
            ),
            "failed" => ("failed", "Failed"),
            "blocked" => ("failed", "Blocked"),
            "cancelled" => ("cancelled", "Cancelled"),
            _ => ("unknown", "Outcome unknown"),
        };
        let mut steps = Vec::with_capacity(4);
        steps.push("Requested".into());
        if row.executing_ms.is_some() {
            steps.push("Started".into());
        }
        if row.dispatched_ms.is_some() {
            steps.push("Dispatched".into());
        }
        match row.state.as_str() {
            "requested" | "running" => {}
            "approval" => steps.push("Waiting".into()),
            "paused" => steps.push("Paused".into()),
            _ => steps.push(detail.into()),
        }
        let origin = if row.source == "iphone" {
            "iPhone"
        } else {
            if cfg!(windows) {
                "PC"
            } else {
                "Mac"
            }
        };
        let target = row.target.map(|app| {
            let mut name = app.trim_end_matches(".exe").to_owned();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            name
        });
        let title = match (row.kind.as_str(), target.as_deref()) {
            ("open", Some(app)) => format!("Open {app}"),
            ("minimize", Some(app)) => format!("Minimize {app}"),
            (_, Some(app)) => format!("{title} · {app}"),
            _ => title.into(),
        };
        Self {
            id: format!("haste:{}", row.id),
            revision: row.revision.to_string(),
            title,
            source: "Haste".into(),
            harness: "Haste".into(),
            model: None,
            project: target,
            state: state.into(),
            detail: if row.state == "completed" {
                detail.into()
            } else {
                format!("{detail} · {origin}")
            },
            updated_ms: row
                .finished_ms
                .or(row.dispatched_ms)
                .or(row.executing_ms)
                .unwrap_or(row.requested_ms),
            workers: Vec::new(),
            evidence: Some(Evidence {
                steps,
                passed: None,
                failed: None,
                artifact: None,
                changes: row.changes,
                files: Vec::new(),
                more_files: false,
            }),
            action: None,
            choices: Vec::new(),
        }
    }
}

fn priority(item: &Item) -> u8 {
    match item.state.as_str() {
        "waiting" => 0,
        "working" => 1,
        "idle" => 3,
        _ => 2,
    }
}

impl Feed {
    fn merge(&mut self, source: &str, items: Result<Vec<Item>, String>) {
        match items {
            Ok(items) => {
                self.sources.push(source.into());
                self.items.extend(items);
            }
            Err(_) => self.unavailable.push(source.into()),
        }
    }

    fn collect_results(&mut self, mut records: Vec<Record>, days: u32) {
        // Session outcomes remain source-backed: don't write another copy of
        // a session title, model, worker or project to the Mac's journal.
        if days != 0 {
            let cutoff = journal::cutoff(days);
            self.history.extend(
                self.items
                    .iter()
                    .filter(|item| item.is_result() && item.updated_ms > cutoff)
                    .map(|item| Item {
                        id: item.id.clone(),
                        revision: item.revision.clone(),
                        title: item.title.clone(),
                        source: item.source.clone(),
                        harness: item.harness.clone(),
                        state: item.state.clone(),
                        detail: item.detail.clone(),
                        updated_ms: item.updated_ms,
                        evidence: item.evidence.as_ref().map(|report| Evidence {
                            steps: report.steps.clone(),
                            passed: report.passed,
                            failed: report.failed,
                            changes: report.changes.clone(),
                            artifact: None,
                            files: Vec::new(),
                            more_files: false,
                        }),
                        model: None,
                        project: None,
                        workers: Vec::new(),
                        action: None,
                        choices: Vec::new(),
                    }),
            );
        }

        // A long-running task can finish after a much newer request. Select
        // by completion time, retaining the journal order for ties.
        records.sort_by_key(|row| std::cmp::Reverse(row.finished_ms));
        let mut saved = 0;
        let mut recent = 0;
        for row in records {
            // A reply has its own receipt, not a second task.
            if matches!(row.kind.as_str(), "direct_work" | "dictation" | "dictate") {
                continue;
            }
            if row.finished_ms.is_none() {
                let mut item = Item::from(row);
                crate::session::live::project(&mut item);
                super::host::project(&mut item);
                self.items.push(item);
                continue;
            }

            // Keep one-shot shortcuts and ended questions in History without
            // crowding idle sessions out of Activity.
            let show = recent < 16
                && row.state != "question"
                && !(matches!(row.state.as_str(), "verified" | "completed")
                    && matches!(
                        row.kind.as_str(),
                        "speakers"
                            | "open"
                            | "minimize"
                            | "command"
                            | "apps"
                            | "displays"
                            | "system"
                            | "playback"
                    ));
            if saved < 32 {
                let item = Item::from(row);
                if show {
                    self.items.push(item.clone());
                }
                self.history.push(item);
                saved += 1;
            } else if show {
                self.items.push(Item::from(row));
            }
            recent += usize::from(show);
        }
    }

    fn deduplicate(items: &mut Vec<Item>) {
        // An ambiguous source address cannot safely receive a reply.
        items.sort_unstable_by(|a, b| {
            a.id.cmp(&b.id)
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
        });
        items.dedup_by(|other, kept| {
            if other.id != kept.id {
                return false;
            }
            kept.action = None;
            kept.choices.clear();
            true
        });
    }

    fn bound(&mut self) {
        Self::deduplicate(&mut self.items);
        Self::deduplicate(&mut self.history);
        self.history
            .sort_by_key(|item| std::cmp::Reverse(item.updated_ms));
        self.items.sort_unstable_by(|a, b| {
            priority(a)
                .cmp(&priority(b))
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
        // Independent budgets: clearing Activity cannot change which History
        // results fit. Leave the rest of the 64 KiB frame for the envelope.
        let mut buf = Vec::new();
        for (items, mut remaining) in [
            (&mut self.items, 45 * 1024usize),
            (&mut self.history, 16 * 1024usize),
        ] {
            items.retain(|item| {
                buf.clear();
                if serde_json::to_writer(&mut buf, item).is_err() || buf.len() >= remaining {
                    return false;
                }
                remaining -= buf.len() + 1;
                true
            });
        }
    }
}

fn policy(source: &str, excluded: &[String]) -> bool {
    inventory::allowed_name(source, excluded)
        && (source != "Compi"
            || ["com.compi.app", "compi-daemon"]
                .iter()
                .all(|name| inventory::allowed_name(name, excluded)))
}

async fn capture() -> Result<Feed, String> {
    let settings = inventory::settings()?;
    let excluded = &settings.excluded_apps;
    let compi = async {
        if !policy("Compi", excluded) {
            return None;
        }
        Some(
            tokio::time::timeout(Duration::from_secs(2), work::snapshot())
                .await
                .unwrap_or_else(|_| Err("Compi timed out.".into())),
        )
    };
    let omp = async {
        if !policy("OMP", excluded) {
            return None;
        }
        Some(omp::snapshot().await)
    };
    let (compi, omp) = tokio::join!(compi, omp);
    tokio::task::spawn_blocking(move || {
        let activity = journal::activity().map_err(|e| e.message)?;
        let mut feed = Feed {
            machine: activity.machine,
            items: Vec::new(),
            history: Vec::new(),
            sources: Vec::new(),
            unavailable: Vec::new(),
        };
        if activity.online {
            feed.sources.push("Haste".into());
        } else {
            feed.unavailable.push("Haste".into());
        }
        if let Some(items) = compi {
            feed.merge("Compi", items);
        }
        if let Some(items) = omp {
            feed.merge("OMP", items);
        }
        let current = inventory::settings()?;
        if current.excluded_apps != settings.excluded_apps
            || current.retention_days != settings.retention_days
        {
            return Err(if cfg!(windows) {
                "Privacy settings changed. Refresh Activity.".into()
            } else {
                "Mac privacy settings changed. Refresh Activity.".into()
            });
        }
        let strict = current.approval_policy == ApprovalPolicy::Strict;
        journal::filter_claimed(&mut feed.items, strict || !activity.online)?;
        feed.collect_results(activity.records, current.retention_days);
        journal::filter_hidden(&mut feed.items, &current.dismissed_activity)?;
        feed.bound();
        Ok(feed)
    })
    .await
    .map_err(|_| "Could not read Activity.".to_string())?
}

pub(super) type Update = Option<Result<Feed, String>>;
static STREAM: Mutex<Weak<watch::Sender<Update>>> = Mutex::new(Weak::new());
pub(crate) static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn desktop(feed: &Feed) -> Feed {
    let mut items = feed.items.clone();
    for item in items
        .iter_mut()
        .filter(|i| i.source == "Haste" && !i.is_result())
    {
        crate::session::live::project(item);
    }
    crate::session::live::decorate(&mut items);
    Feed {
        machine: feed.machine.clone(),
        items,
        history: Vec::new(),
        sources: feed.sources.clone(),
        unavailable: feed.unavailable.clone(),
    }
}

pub fn task_id(id: u64) -> Option<String> {
    crate::session::live::task_id(id)
}

pub fn dismiss(keys: Vec<[u8; 32]>) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let offline = || {
        if cfg!(windows) {
            "Open Haste on this PC to update Activity.".to_owned()
        } else {
            "Open Haste on your Mac to update Activity.".to_owned()
        }
    };
    OWNER
        .get()
        .ok_or_else(offline)?
        .send(Message::Dismiss(keys, tx))
        .map_err(|_| offline())?;
    rx.recv().map_err(|_| offline())?.map_err(|e| e.message)?;
    CHANGED.notify_one();
    Ok(())
}

pub fn subscribe() -> watch::Receiver<Update> {
    if let Some(super::Owner::Desktop(client)) = OWNER.get() {
        return client.subscribe();
    }
    let mut stream = STREAM.lock().unwrap();
    if let Some(tx) = stream.upgrade().filter(|tx| !tx.is_closed()) {
        let mut rx = tx.subscribe();
        if rx.borrow().is_some() {
            rx.mark_changed();
        }
        return rx;
    }
    let (tx, rx) = watch::channel(None);
    let tx = Arc::new(tx);
    *stream = Arc::downgrade(&tx);
    tokio::spawn(async move {
        loop {
            let update = capture().await;
            let delay = Duration::from_secs(if update.is_err() { 6 } else { 2 });
            tx.send_if_modified(|last| {
                if last.as_ref() == Some(&update) {
                    return false;
                }
                *last = Some(update);
                true
            });
            tokio::select! {
                _ = tokio::time::sleep(delay) => (),
                _ = CHANGED.notified() => (),
                _ = tx.closed() => break,
            }
        }
    });
    rx
}

pub fn claim_key(id: &str, revision: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(id.as_bytes())
        .chain_update([0])
        .chain_update(revision.as_bytes())
        .finalize()
        .into()
}

pub(crate) enum TaskState {
    Waiting { plan: bool },
    Working { paused: bool },
    Stopping,
}

impl Item {
    // Use the same public projection for an attached desktop and a standalone
    // session. A fresh actor revision must also replace any old controls.
    pub(crate) fn project_task(&mut self, revision: &str, state: TaskState) {
        revision.clone_into(&mut self.revision);
        self.action = None;
        self.choices.clear();
        match state {
            TaskState::Waiting { plan } => {
                self.state = "waiting".into();
                self.detail = if cfg!(windows) {
                    "Review on your PC."
                } else {
                    "Review on your Mac."
                }
                .into();
                // Alerts recognize binary plans by the fixed button labels.
                // Review text and user-specific options require a separate grant.
                if plan {
                    self.action = Some("answer".into());
                    self.choices = crate::session::live::PLAN.map(String::from).into();
                }
            }
            TaskState::Working { paused } => {
                self.state = "working".into();
                self.action = Some("stop".into());
                if paused {
                    self.detail = "Paused".into();
                }
            }
            TaskState::Stopping => {
                self.state = "working".into();
                self.detail = "Stopping…".into();
            }
        }
    }

    pub(crate) fn is_result(&self) -> bool {
        matches!(
            self.state.as_str(),
            "finished" | "failed" | "cancelled" | "unknown"
        )
    }

    pub fn available_action(&self) -> Option<&str> {
        match self.action.as_deref()? {
            "answer" if self.state == "waiting" && !self.choices.is_empty() => Some("answer"),
            "follow_up" if matches!(self.state.as_str(), "idle" | "finished") => Some("follow_up"),
            "stop"
                if self.state == "working"
                    && ((self.source == "OMP"
                        && self.harness == "OMP"
                        && self.id.starts_with("omp:"))
                        || (self.source == "Haste"
                            && self.harness == "Haste"
                            && self.id.starts_with("haste:")))
                    && self.choices.is_empty() =>
            {
                Some("stop")
            }
            _ => None,
        }
    }
}

pub(crate) fn matches(item: &Item, revision: &str, action: &str, text: &str) -> bool {
    revision == item.revision
        && item.available_action() == Some(action)
        && match action {
            "answer" => item.choices.iter().any(|choice| choice == text),
            "follow_up" => true,
            "stop" => text == "stop",
            _ => false,
        }
}

pub(super) fn validate_access(source: &str) -> Result<(), String> {
    let current = inventory::settings()?;
    if !policy(source, &current.excluded_apps) || current.approval_policy == ApprovalPolicy::Strict
    {
        return Err(if cfg!(windows) {
            "Reply in the original app on this PC."
        } else {
            "Reply in the original app on your Mac."
        }
        .into());
    }
    Ok(())
}

/// Read only the source's current final answer. This isn't a direction: no
/// replay claim, request receipt or copy in the shared Activity stream.
pub async fn answer(id: &str, revision: &str) -> Result<String, String> {
    const UNAVAILABLE: &str = "Check the answer in the original session.";
    let source = if id.starts_with("compi:") {
        "Compi"
    } else if id.starts_with("omp:") {
        "OMP"
    } else {
        return Err(UNAVAILABLE.into());
    };
    let excluded = inventory::settings()?.excluded_apps;
    if !policy(source, &excluded) {
        return Err(UNAVAILABLE.into());
    }
    let text = if source == "Compi" {
        work::answer(id, revision).await?
    } else {
        omp::answer(id, revision).await?
    };
    inventory::revalidate(&excluded)?;
    if text.len() > 24 * 1024 || text.trim().is_empty() || text.contains('\0') {
        return Err(UNAVAILABLE.into());
    }
    Ok(text)
}

pub async fn respond(
    source: crate::trace::Source,
    id: String,
    revision: String,
    action: String,
    text: String,
) -> Result<String, String> {
    use crate::trace::{Request, Status, Verification};
    let request = (action == "follow_up").then(|| Request::follow_up(source));
    let result = respond_inner(id, revision, action, text).await;
    if let Some(request) = request {
        match &result {
            Ok(_) => request.finish(Status::Completed, Verification::NotApplicable),
            Err(_) => request.finish(Status::Failed, Verification::Unconfirmed),
        }
    }
    result
}

async fn respond_inner(
    id: String,
    revision: String,
    action: String,
    text: String,
) -> Result<String, String> {
    if text.trim().is_empty() || text.len() > 4096 || text.contains('\0') {
        return Err("Enter a shorter, non-empty reply.".into());
    }
    if id.starts_with("haste:") {
        if matches!(OWNER.get(), Some(super::Owner::Local(_))) {
            return super::host::control_task(id, revision, action, text).await;
        }
        return crate::session::live::respond(&id, &revision, &action, &text).await;
    }
    let source = if id.starts_with("compi:") {
        "Compi"
    } else if id.starts_with("omp:") {
        "OMP"
    } else {
        return Err("This session can't receive a reply.".into());
    };
    validate_access(source)?;
    let fresh = capture().await?;
    let mut candidates = fresh
        .items
        .iter()
        .filter(|item| item.id == id && item.source == source);
    if !candidates
        .next()
        .is_some_and(|item| matches(item, &revision, &action, &text))
        || candidates.next().is_some()
    {
        return Err("This session changed or already received a request. Refresh Activity.".into());
    }
    let (tx, rx) = oneshot::channel();
    let offline = || {
        if cfg!(windows) {
            "Open Haste on this PC before replying.".to_string()
        } else {
            "Open Haste on your Mac before replying.".to_string()
        }
    };
    OWNER
        .get()
        .ok_or_else(offline)?
        .try_send(Message::Claim(claim_key(&id, &revision), tx))
        .map_err(|_| offline())?;
    if !rx.await.map_err(|_| offline())?.map_err(|e| e.message)? {
        return Err("This session already received a request.".into());
    }
    validate_access(source)?;
    let local = super::current().is_none().then(|| {
        Request::begin(
            &crate::storage::HistoryEntry::new_id(),
            "desktop",
            "direct_work",
        )
    });
    if let Some(receipt) = &local {
        receipt.executing();
    }
    let result = if source == "Compi" {
        work::respond(&id, &revision, &action, &text).await
    } else {
        omp::respond(&id, &revision, &action, &text).await
    };
    if let Some(receipt) = local {
        receipt.finish(match &result {
            Ok(_) => State::Completed,
            Err(e) if e.starts_with("unknown:") => State::Unknown,
            Err(_) => State::Blocked,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(kind: &str, state: &str) -> Record {
        Record {
            id: "one".into(),
            source: "desktop".into(),
            kind: kind.into(),
            target: None,
            requested_ms: 1,
            executing_ms: Some(2),
            dispatched_ms: None,
            finished_ms: Some(3),
            state: state.into(),
            revision: 3,
            changes: None,
        }
    }

    #[test]
    fn ended_question_is_not_a_pending_decision_and_app_proof_requires_success() {
        let ended = Item::from(receipt("task", "question"));
        assert_eq!(ended.state, "finished");
        assert_eq!(ended.available_action(), None);
        let mut result = receipt("paused_playback", "verified");
        result.target = Some("Spotify".into());
        let paused = Item::from(result);
        assert_eq!(paused.title, "Pause playback · Spotify");
        assert_eq!(paused.project.as_deref(), Some("Spotify"));
        let host = if cfg!(windows) { "PC" } else { "Mac" };
        assert_eq!(paused.detail, format!("Playback paused · {host}"));
        let unconfirmed = Item::from(receipt("paused_playback", "unknown"));
        assert_eq!(unconfirmed.detail, format!("Outcome unknown · {host}"));
    }

    #[test]
    fn history_precedes_cleanup_and_does_not_grant_session_controls() {
        let mut session = Item::from(receipt("task", "completed"));
        session.id = "omp:turn".into();
        session.source = "OMP".into();
        session.updated_ms = super::super::now_unix_ms();
        session.action = Some("follow_up".into());
        session.evidence.as_mut().unwrap().artifact =
            Some("https://github.com/example/private/pull/1".into());
        let mut feed = Feed {
            machine: "mac".into(),
            items: vec![session],
            history: Vec::new(),
            sources: vec![],
            unavailable: vec![],
        };
        let mut brief = receipt("open", "verified");
        brief.id = "shortcut".into();
        brief.finished_ms = Some(4);
        let mut reply = receipt("direct_work", "completed");
        reply.id = "reply".into();
        let mut dictation = receipt("dictation", "completed");
        dictation.id = "dictation".into();
        feed.collect_results(vec![receipt("task", "failed"), brief, reply, dictation], 30);
        assert_eq!(feed.items.len(), 2);
        feed.items.clear();
        feed.bound();
        assert_eq!(
            feed.history
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["omp:turn", "haste:shortcut", "haste:one"]
        );
        assert!(feed.history.iter().all(|i| i.available_action().is_none()));
        assert!(feed.history[0]
            .evidence
            .as_ref()
            .unwrap()
            .artifact
            .is_none());
        assert_eq!(feed.history[2].state, "failed");
    }

    #[test]
    fn duplicate_addresses_show_the_newest_observation_but_never_accept_a_reply() {
        let mut first = Item::from(receipt("task", "completed"));
        first.state = "working".into();
        first.action = Some("stop".into());
        assert_eq!(first.available_action(), Some("stop"));
        let mut next = first.clone();
        next.updated_ms += 1;
        next.revision = "4".into();
        let mut feed = Feed {
            machine: "mac".into(),
            items: vec![first, next],
            history: Vec::new(),
            sources: vec![],
            unavailable: vec![],
        };
        feed.bound();
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].revision, "4");
        assert_eq!(feed.items[0].available_action(), None);
    }
}
