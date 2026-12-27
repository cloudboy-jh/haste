//! One latest-value stream for visible Activity views. Only live adapters can
//! offer a reply. Receipts and process discovery are never reply targets.
use super::{inventory, journal, omp, Message, Record, Request, State, OWNER};
use crate::integrations::compi::work;
use crate::storage::ApprovalPolicy;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Feed {
    pub machine: String,
    pub items: Vec<Item>,
    pub sources: Vec<String>,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

/// The last one to four observed milestones, including the current one.
/// Counts are reported results, never inferred from a successful turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Evidence {
    pub steps: Vec<String>,
    pub passed: Option<u32>,
    pub failed: Option<u32>,
    pub artifact: Option<String>,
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
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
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
            "speakers" => "Mac volume",
            "direct_work" => "Session request",
            "multiple" => "Multiple actions",
            "command" => "Command",
            _ => "Haste task",
        };
        let (state, detail) = match row.state.as_str() {
            "approval" => ("waiting", "Needs approval on your Mac"),
            "paused" => ("waiting", "Paused on your Mac"),
            "question" => ("waiting", "Check Haste on your Mac"),
            "requested" => ("working", "Requested"),
            "running" => ("working", "In progress"),
            "verified" => ("finished", "Verified"),
            "completed" => ("finished", "Completed"),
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
            "approval" | "question" => steps.push("Waiting".into()),
            "paused" => steps.push("Paused".into()),
            _ => steps.push(detail.into()),
        }
        let origin = if row.source == "iphone" {
            "iPhone"
        } else {
            "Mac"
        };
        Self {
            id: format!("haste:{}", row.id),
            revision: row.revision.to_string(),
            title: title.into(),
            source: "Haste".into(),
            harness: "Haste".into(),
            model: None,
            project: None,
            state: state.into(),
            detail: format!("{detail} · {origin}"),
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

    fn bound(&mut self) {
        self.items.sort_unstable_by(|a, b| {
            priority(a)
                .cmp(&priority(b))
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
        // Account for JSON escaping before writing to the phone's bounded frame.
        let mut remaining = 45 * 1024usize;
        let mut buf = Vec::new();
        self.items.retain(|item| {
            buf.clear();
            if serde_json::to_writer(&mut buf, item).is_err() || buf.len() >= remaining {
                return false;
            }
            remaining -= buf.len() + 1;
            true
        });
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
        if current.excluded_apps != settings.excluded_apps {
            return Err("Mac app exclusions changed. Refresh Activity.".into());
        }
        let strict = current.approval_policy == ApprovalPolicy::Strict;
        journal::filter_claimed(&mut feed.items, strict || !activity.online)?;
        // Keep idle sessions reachable even with a long local command history.
        let mut recent = 0;
        for row in activity.records {
            if row.finished_ms.is_some() {
                recent += 1;
                if recent > 16 {
                    continue;
                }
            }
            feed.items.push(row.into());
        }
        feed.bound();
        Ok(feed)
    })
    .await
    .map_err(|_| "Could not read Activity.".to_string())?
}

type Update = Option<Result<Feed, String>>;
static STREAM: Mutex<Weak<watch::Sender<Update>>> = Mutex::new(Weak::new());

pub fn subscribe() -> watch::Receiver<Update> {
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
                _ = tx.closed() => break,
            }
        }
    });
    rx
}

pub(super) fn claim_key(id: &str, revision: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(id.as_bytes())
        .chain_update([0])
        .chain_update(revision.as_bytes())
        .finalize()
        .into()
}

impl Item {
    pub fn available_action(&self) -> Option<&str> {
        match self.action.as_deref()? {
            "answer" if self.state == "waiting" && !self.choices.is_empty() => Some("answer"),
            "follow_up" if matches!(self.state.as_str(), "idle" | "finished") => Some("follow_up"),
            "stop"
                if self.state == "working"
                    && self.source == "OMP"
                    && self.harness == "OMP"
                    && self.id.starts_with("omp:")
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
        return Err("Reply in the original app on your Mac.".into());
    }
    Ok(())
}

pub async fn respond(
    id: String,
    revision: String,
    action: String,
    text: String,
) -> Result<String, String> {
    if text.trim().is_empty() || text.len() > 4096 || text.contains('\0') {
        return Err("Enter a shorter, non-empty reply.".into());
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
    let offline = || "Open Haste on your Mac before replying.".to_string();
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
