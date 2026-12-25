//! Home and Activity share one feed. Only Machines needs the process inventory.
//! A reply outlives either subscription.
mod cards;
pub(crate) use cards::cards;
mod panes;
mod sample;

use crate::settings::{SettingsState, Tab, UiAction};
use haste_core::daemon::{
    self,
    feed::{self, Feed, Item},
    inventory::Inventory,
};
use rune::{AppHandle, TextEdit};
use std::collections::HashMap;
use tokio::sync::{oneshot, watch};

pub(crate) use panes::view;

#[derive(Default)]
struct Subscription {
    epoch: u64,
    stop: Option<oneshot::Sender<()>>,
}

impl Subscription {
    fn start(&mut self, inventory: bool) -> UiAction {
        self.epoch += 1;
        let (stop, closed) = oneshot::channel();
        self.stop = Some(stop);
        UiAction::WatchActivity {
            inventory,
            epoch: self.epoch,
            closed,
        }
    }

    fn current(&self, epoch: u64) -> bool {
        self.stop.is_some() && self.epoch == epoch
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) visible: bool,
    card: Option<String>,
    activity: Subscription,
    inventory: Subscription,
    feed: Option<Result<Feed, String>>,
    local: Option<Result<Local, String>>,
    machines: bool,
    selected: Option<String>,
    inspected: Option<String>,
    reviewed: Option<String>,
    drafts: HashMap<String, TextEdit>,
    receipts: HashMap<String, Receipt>,
}

// Project the inventory before it reaches the UI. In particular, don't copy the
// entire process table to show the names of a handful of terminal hosts.
struct Local {
    apps: Vec<(String, usize)>,
    terminals: Vec<String>,
    agents: Vec<daemon::inventory::Agent>,
}

impl From<&Inventory> for Local {
    fn from(local: &Inventory) -> Self {
        use daemon::inventory::Terminal;
        let mut windows = HashMap::new();
        for win in &local.windows {
            *windows.entry(win.process).or_insert(0) += 1;
        }
        let apps = local
            .apps
            .iter()
            .map(|app| {
                (
                    app.name.clone(),
                    windows.get(&app.process).copied().unwrap_or(0),
                )
            })
            .collect();
        let terminals = local
            .terminals
            .iter()
            .map(|terminal| match terminal {
                Terminal::Host { process } | Terminal::Shell { process } => {
                    let kind = if matches!(terminal, Terminal::Host { .. }) {
                        "Host"
                    } else {
                        "Shell"
                    };
                    match local.processes.iter().find(|row| row.id == *process) {
                        Some(row) => format!("{} · {kind} · PID {}", row.executable, process.pid),
                        None => format!("{kind} · PID {}", process.pid),
                    }
                }
                Terminal::TmuxPane {
                    session,
                    window,
                    pane,
                    attached,
                    ..
                } => format!(
                    "tmux · Session {session} · Window {window} · Pane {pane} · {}",
                    if *attached { "Attached" } else { "Detached" }
                ),
            })
            .collect();
        Self {
            apps,
            terminals,
            agents: local.agents.clone(),
        }
    }
}

struct Receipt {
    revision: String,
    result: Option<Result<String, String>>,
}

impl Receipt {
    fn blocks(&self, revision: &str) -> bool {
        match &self.result {
            None => true,
            Some(Ok(_)) => self.revision == revision,
            Some(Err(message)) => self.revision == revision && message.starts_with("unknown:"),
        }
    }
}

impl Workspace {
    fn id(&self) -> Option<&str> {
        if self.machines {
            &self.inspected
        } else {
            &self.selected
        }
        .as_deref()
    }

    fn snapshot(&self) -> Option<&Feed> {
        self.feed.as_ref()?.as_ref().ok()
    }

    fn item(&self) -> Option<&Item> {
        let id = self.id()?;
        self.snapshot()?.items.iter().find(|item| item.id == id)
    }

    fn select(&mut self, id: Option<String>) {
        if self.machines {
            self.inspected = id;
        } else {
            self.selected = id;
        }
        self.review();
    }

    fn review(&mut self) {
        let Some(item) = self.item() else {
            self.reviewed = None;
            return;
        };
        let revision = item.revision.clone();
        if item.action.as_deref() == Some("follow_up") {
            let id = item.id.clone();
            self.drafts.entry(id).or_default();
        }
        self.reviewed = Some(revision);
    }

    fn update(&mut self, result: Result<Feed, String>) {
        // Never substitute another item if the one under review disappeared.
        self.feed = Some(result);
        if self.selected.is_none() {
            self.selected = self.snapshot().and_then(|feed| {
                feed.items
                    .iter()
                    .filter(|i| i.state != "idle")
                    .min_by_key(|i| section(i))
                    .map(|item| item.id.clone())
            });
            if !self.machines {
                self.review();
            }
        }
    }

    pub(crate) fn finish(&mut self, id: String, revision: String, result: Result<String, String>) {
        if result.is_ok() {
            if let Some(draft) = self.drafts.get_mut(&id) {
                *draft = TextEdit::default();
            }
        }
        self.receipts.insert(
            id,
            Receipt {
                revision,
                result: Some(result),
            },
        );
    }
}

impl SettingsState {
    pub(crate) fn observe(&mut self, visible: bool) {
        let w = &mut self.workspace;
        let was_visible = std::mem::replace(&mut w.visible, visible);
        let machines = self.tab == Tab::Machines;
        if w.machines != machines {
            w.machines = machines;
            w.inspected = None;
            w.review();
        }
        if self.preview {
            if w.feed.is_none() {
                w.sample(machines);
            }
            return;
        }
        if !visible && !was_visible {
            return;
        }
        if !visible || !self.settings.first_run_complete {
            w.activity.stop = None;
            w.inventory.stop = None;
            w.feed = None;
            w.local = None;
            return;
        }
        if w.activity.stop.is_none() {
            let action = w.activity.start(false);
            self.emit(action);
        }
        if !self.workspace.machines {
            self.workspace.inventory.stop = None;
            self.workspace.local = None;
        } else if self.workspace.inventory.stop.is_none() {
            let action = self.workspace.inventory.start(true);
            self.emit(action);
        }
    }

    fn respond(&mut self, id: &str, revision: &str, choice: Option<&str>) {
        let w = &mut self.workspace;
        let Some(item) = w.item() else { return };
        if self.preview
            || item.id != id
            || item.revision != revision
            || w.reviewed.as_deref() != Some(revision)
            || w.receipts.get(id).is_some_and(|r| r.blocks(revision))
        {
            return;
        }
        let (action, text) = match (item.action.as_deref(), choice) {
            (Some("answer"), Some(answer)) if item.choices.iter().any(|c| c == answer) => {
                ("answer", answer)
            }
            (Some("follow_up"), None) => {
                let Some(edit) = w.drafts.get(id) else { return };
                ("follow_up", edit.text.as_str())
            }
            _ => return,
        };
        if text.trim().is_empty() || text.len() > 4096 {
            return;
        }
        let request = UiAction::Respond {
            id: id.into(),
            revision: revision.into(),
            action: action.into(),
            text: text.into(),
        };
        w.receipts.insert(
            id.into(),
            Receipt {
                revision: revision.into(),
                result: None,
            },
        );
        self.emit(request);
    }
}

// Each sender is held only by the visible page. Epochs also invalidate deliveries
// already waiting on the UI queue when a window closes and immediately reopens.
pub(crate) fn watch(
    app: AppHandle<SettingsState>,
    inventory: bool,
    epoch: u64,
    mut closed: oneshot::Receiver<()>,
) {
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = &mut closed => (),
            _ = async {
                if inventory {
                    forward(daemon::subscribe(), |m| Local::from(&m.inventory), move |result| {
                        app.update_if(move |s, _| {
                            if !s.workspace.inventory.current(epoch) { return false; }
                            s.workspace.local = Some(result);
                            true
                        });
                    }).await;
                } else {
                    forward(feed::subscribe(), Feed::clone, move |result| {
                        app.update_if(move |s, _| {
                            if !s.workspace.activity.current(epoch) { return false; }
                            s.workspace.update(result);
                            true
                        });
                    }).await;
                }
            } => (),
        }
    });
}

async fn forward<T, U>(
    mut rx: watch::Receiver<Option<Result<T, String>>>,
    project: fn(&T) -> U,
    deliver: impl Fn(Result<U, String>),
) {
    rx.mark_changed();
    while rx.changed().await.is_ok() {
        let next = rx
            .borrow_and_update()
            .as_ref()
            .map(|r| r.as_ref().map(project).map_err(Clone::clone));
        if let Some(result) = next {
            deliver(result);
        }
    }
    deliver(Err(
        "Connection lost. Close and reopen Activity to reconnect.".into(),
    ));
}

fn section(item: &Item) -> usize {
    match item.state.as_str() {
        "waiting" | "failed" => 0,
        "working" => 1,
        "finished" | "cancelled" => 3,
        "idle" => 4,
        _ => 2,
    }
}
