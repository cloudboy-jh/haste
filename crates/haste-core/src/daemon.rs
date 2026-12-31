//! Per-user Activity owner. Discovery is demand driven; only
//! operational receipts survive a restart. No audio, prompts or window titles.
pub mod feed;
pub mod host;
pub mod inventory;
mod journal;
mod omp;
#[cfg(windows)]
pub use omp::bridge as omp_bridge;
#[cfg_attr(target_os = "macos", path = "daemon/pipe_mac.rs")]
mod pipe;

use crate::agent::run::RunOutcome;
use crate::error::{Error, Result};
use crate::storage::{data_dir, now_unix_ms, HistoryEntry, Settings};
use journal::{Change, Journal};
use std::fs::File;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock, RwLock};
use tokio::sync::watch;
use uuid::Uuid;

pub use journal::{activity, desktop_history, Activity, Record};

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Machine {
    #[serde(flatten)]
    pub inventory: inventory::Inventory,
    pub machine: Option<String>,
    pub tasks: Vec<Record>,
}

impl Machine {
    fn capture() -> Result<Self, String> {
        let inventory = inventory::Inventory::capture()?;
        let active = journal::live().map_err(|e| e.message)?;
        let (machine, tasks) = match active {
            Some(active) => (Some(active.machine), active.records),
            None => (None, Vec::new()),
        };
        Ok(Self {
            inventory,
            machine,
            tasks,
        })
    }
}

/// An observer receives only the latest snapshot. No polling when the last
/// receiver closes; an error replaces the snapshot instead of leaving stale controls.
pub fn subscribe() -> watch::Receiver<Option<Result<Machine, String>>> {
    use std::time::Duration;
    let (tx, rx) = watch::channel(None);
    tokio::spawn(async move {
        loop {
            let snapshot = tokio::task::spawn_blocking(Machine::capture)
                .await
                .unwrap_or_else(|_| {
                    Err(if cfg!(windows) {
                        "Could not read this PC."
                    } else {
                        "Could not read the Mac."
                    }
                    .into())
                });
            let delay = Duration::from_secs(if snapshot.is_ok() { 2 } else { 10 });
            tx.send_if_modified(|last| {
                if last.as_ref() == Some(&snapshot) {
                    return false;
                }
                *last = Some(snapshot);
                true
            });
            tokio::select! {
                _ = tx.closed() => break,
                _ = tokio::time::sleep(delay) => (),
            }
        }
    });
    rx
}

static OWNER: OnceLock<Owner> = OnceLock::new();

enum Owner {
    Local(mpsc::SyncSender<Message>),
    Desktop(host::Client),
}

impl Owner {
    fn send(&self, message: Message) -> Result<()> {
        match self {
            Self::Local(tx) => tx.send(message).map_err(journal::error),
            Self::Desktop(client) => client.send(message),
        }
    }

    fn try_send(&self, message: Message) -> Result<()> {
        match self {
            Self::Local(tx) => tx.try_send(message).map_err(journal::error),
            Self::Desktop(client) => client.send(message),
        }
    }
}

enum Message {
    Update(Ticket, u64, Change),
    Claim([u8; 32], tokio::sync::oneshot::Sender<Result<bool>>),
    Dismiss(Vec<[u8; 32]>, mpsc::Sender<Result<()>>),
    Forget(Option<String>, mpsc::Sender<Result<()>>),
    Prune,
    Detached(tokio::sync::oneshot::Sender<()>),
}

/// Called once, before starting the phone listener or accepting commands.
/// Rendering a preview, querying status and running diagnostics never take ownership.
pub fn start(settings: Arc<RwLock<Settings>>) -> Result<()> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir).map_err(journal::error)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("daemon.lock"))
        .map_err(journal::error)?;
    lock.try_lock().map_err(|_| {
        Error::with_fix(
            "Haste already owns this data directory.",
            "quit the other Haste instance",
        )
    })?;
    let (tx, rx) = mpsc::sync_channel(256);
    // Never wait for SQLite on the microphone or network thread. Keep the
    // lease even if the journal fails: two listeners cannot share a pairing.
    std::thread::Builder::new()
        .name("haste-activity".into())
        .spawn(move || {
            let _lease = lock;
            let days = settings.read().unwrap().retention_days;
            let journal =
                Journal::open(&dir, days).inspect_err(|e| eprintln!("Haste: {}", e.message));
            for message in rx {
                let result = match message {
                    Message::Claim(key, reply) => {
                        let _ = reply.send(match &journal {
                            Ok(db) => db.claim(&key),
                            Err(e) => Err(e.clone()),
                        });
                        continue;
                    }
                    Message::Dismiss(keys, reply) => {
                        let _ = reply.send(match &journal {
                            Ok(db) => db.dismiss(&keys),
                            Err(e) => Err(e.clone()),
                        });
                        continue;
                    }
                    Message::Forget(id, reply) => {
                        let _ = reply.send(match &journal {
                            Ok(db) => db.forget(id.as_deref()),
                            Err(e) => Err(e.clone()),
                        });
                        continue;
                    }
                    Message::Update(ticket, at, change) => {
                        let Ok(db) = &journal else { continue };
                        db.apply(&ticket.0, at, change, &settings)
                    }
                    Message::Detached(done) => {
                        let result = journal
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|db| db.detach(settings.read().unwrap().retention_days));
                        let _ = done.send(());
                        result
                    }
                    Message::Prune => {
                        let Ok(db) = &journal else { continue };
                        let days = settings.read().unwrap().retention_days;
                        db.prune(days)
                    }
                };
                if let Err(e) = result {
                    eprintln!("Haste: {}", e.message);
                }
            }
        })
        .map_err(journal::error)?;
    OWNER
        .set(Owner::Local(tx))
        .map_err(|_| Error::new("Activity is already running."))
}

pub fn prune() {
    if let Some(owner) = OWNER.get() {
        let _ = owner.send(Message::Prune);
    }
}

pub fn forget(history_id: Option<String>) -> Result<()> {
    let Some(owner) = OWNER.get() else {
        return Ok(());
    };
    let (tx, rx) = mpsc::channel();
    owner.send(Message::Forget(history_id, tx))?;
    rx.recv().map_err(journal::error)?
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) enum State {
    Verified,
    Completed,
    Blocked,
    Unknown,
    Failed,
    Cancelled,
    Question,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Completed => "completed",
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Question => "question",
        }
    }
}

/// Tickets can cross task and blocking-worker boundaries but cannot finish
/// a request. Late progress is ignored once the owning request closes.
#[derive(Clone, Debug)]
pub(crate) struct Ticket(Arc<str>);

tokio::task_local! { static CURRENT: Option<Ticket>; }

pub(crate) fn current() -> Option<Ticket> {
    CURRENT.try_with(Clone::clone).ok().flatten()
}

#[cfg(target_os = "macos")]
pub(crate) fn current_id() -> Option<String> {
    CURRENT
        .try_with(|t| t.as_ref().map(|ticket| ticket.0.to_string()))
        .ok()
        .flatten()
}

#[cfg(target_os = "macos")]
pub(crate) async fn with_ticket<T: Future>(id: Option<String>, future: T) -> T::Output {
    CURRENT.scope(id.map(|s| Ticket(s.into())), future).await
}

pub(crate) fn scope<T: Future>(
    request: Option<&Request>,
    future: T,
) -> impl Future<Output = T::Output> + use<T> {
    CURRENT.scope(request.and_then(|r| r.ticket.clone()), future)
}

impl Ticket {
    fn send(&self, change: Change) {
        if let Some(owner) = OWNER.get() {
            let _ = owner.send(Message::Update(self.clone(), now_unix_ms(), change));
        }
    }

    pub(crate) fn dispatched(&self, op: &'static str, exe: &str) {
        self.send(Change::Dispatch(op.into(), exe.to_owned()));
    }

    pub(crate) fn kind(&self, kind: &'static str) {
        self.send(Change::Kind(kind.into()));
    }

    pub(crate) fn changes(&self, counts: feed::Changes) {
        self.send(Change::Changes(counts));
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    ticket: Option<Ticket>,
    // A borrowed phone ticket stays owned by the server, even if the
    // desktop worker is cancelled or loses its result channel.
    owner: AtomicBool,
}

pub(crate) fn phone(id: Uuid, kind: &'static str) -> Request {
    Request::begin(&id.to_string(), "iphone", kind)
}

impl Request {
    fn begin(id: &str, source: &'static str, kind: &'static str) -> Self {
        let ticket = OWNER.get().map(|_| Ticket(id.into()));
        if let Some(ticket) = &ticket {
            ticket.send(Change::Begin(source.into(), kind.into()));
        }
        Self {
            ticket,
            owner: AtomicBool::new(true),
        }
    }

    pub(crate) fn desktop() -> Self {
        Self::begin(&HistoryEntry::new_id(), "desktop", "task")
    }

    pub(crate) fn borrowed(ticket: Option<Ticket>) -> Self {
        Self {
            ticket,
            owner: AtomicBool::new(false),
        }
    }

    pub(crate) fn activity_id(&self) -> Option<&str> {
        self.ticket.as_ref().map(|ticket| ticket.0.as_ref())
    }

    pub(crate) fn executing(&self) {
        self.progress("running");
    }

    pub(crate) fn progress(&self, state: &'static str) {
        if let Some(ticket) = &self.ticket {
            ticket.send(Change::Progress(state.into()));
        }
    }

    /// Project only fixed outcomes from a checked action, not arbitrary model
    /// output, track names, tab titles or the user's request.
    pub(crate) fn app_result(&self, summary: &str) {
        let Some(ticket) = &self.ticket else { return };
        let (kind, app) = match summary {
            "Spotify is paused." => ("paused_playback", "Spotify"),
            "Apple Music is paused." => ("paused_playback", "Apple Music"),
            "Opened one inactive tab in Brave." => ("blank_tab", "Brave"),
            _ => return,
        };
        ticket.send(Change::AppResult(kind.into(), app.into()));
    }

    pub(crate) fn finish_task(&self, result: &RunOutcome, history: Option<&str>) {
        if let (Some(ticket), Some(id)) = (&self.ticket, history) {
            ticket.send(Change::History(id.to_owned()));
        }
        self.finish(match result {
            RunOutcome::Done { artifacts, summary } => {
                // A model's answer isn't independent evidence of execution.
                let report = &artifacts.report;
                if report.model_calls == 0 {
                    if let [attempt] = report.attempts.as_slice() {
                        if attempt.code == "ok"
                            && attempt.completed == attempt.requested
                            && matches!(attempt.action.as_str(), "media_control" | "browser_tabs")
                        {
                            self.app_result(summary);
                        }
                    }
                }
                if report.model_calls == 0
                    && !report.attempts.is_empty()
                    && report
                        .attempts
                        .iter()
                        .all(|a| a.code == "ok" && a.completed == a.requested)
                {
                    State::Verified
                } else {
                    State::Completed
                }
            }
            RunOutcome::Question { .. } => State::Question,
            RunOutcome::Cancelled => State::Cancelled,
            RunOutcome::Stuck { note } | RunOutcome::Error { message: note } => {
                match crate::control::code(note) {
                    "blocked" | "denied" => State::Blocked,
                    "unverified" | "uncertain" | "partial" | "timeout" => State::Unknown,
                    _ => State::Failed,
                }
            }
            RunOutcome::Limit { .. } => State::Failed,
        });
    }

    pub(crate) fn finish(&self, state: State) {
        if self.owner.swap(false, Ordering::Relaxed) {
            if let Some(ticket) = &self.ticket {
                ticket.send(Change::Finish(state));
            }
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.finish(State::Unknown);
    }
}
