//! Only Machines subscribes to the process inventory. Replies and selection
//! outlive the window's subscriptions.
mod cards;
mod history;
mod machine;
pub use machine::MachineRequest;
use machine::{Computer, Dashboard, InventoryPage};
mod panes;
mod progress;
mod sample;
mod work;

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
pub(crate) use work::home::home_card;

#[derive(Default)]
struct Subscription {
    epoch: u64,
    stop: Option<oneshot::Sender<()>>,
}

impl Subscription {
    fn start(&mut self) -> oneshot::Receiver<()> {
        self.epoch += 1;
        let (stop, closed) = oneshot::channel();
        self.stop = Some(stop);
        closed
    }

    fn current(&self, epoch: u64) -> bool {
        self.stop.is_some() && self.epoch == epoch
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) visible: bool,
    history: history::History,
    work: work::Review,
    search: Option<TextEdit>,
    filtering: bool,
    filter: Option<usize>,
    more: bool,
    clearing: bool,
    pub(crate) links: HashMap<String, String>,
    playback: HashMap<String, Option<Result<String, String>>>,
    activity: Subscription,
    inventory: Subscription,
    feed: Option<Result<Feed, String>>,
    machine: Dashboard,
    machines: bool,
    selected: Option<String>,
    swipe: f32,
    inspected: Option<String>,
    reviewed: Option<String>,
    confirming_stop: Option<(String, String)>,
    open_error: Option<String>,
    drafts: HashMap<String, TextEdit>,
    receipts: HashMap<String, Receipt>,
}

fn quantity(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

enum Reply<'a> {
    Answer(&'a str),
    FollowUp,
    Stop,
}

fn can_stop(item: &Item) -> bool {
    item.available_action() == Some("stop")
}

fn artifact(item: &Item) -> Option<&str> {
    item.evidence
        .as_ref()?
        .artifact
        .as_deref()
        .filter(|url| feed::valid_artifact(url))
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

    pub(crate) fn select(&mut self, id: Option<String>) {
        if self.machines {
            self.inspected = id;
        } else {
            self.selected = id;
        }
        self.review();
    }

    fn select_presented(&mut self, id: &str, revision: &str) {
        self.select(Some(id.into()));
        // The source may have changed between pointer down and release.
        if self.reviewed.as_deref() != Some(revision) {
            self.reviewed = None;
        }
    }

    fn review(&mut self) {
        self.work.reset();
        self.more = false;
        self.confirming_stop = None;
        self.open_error = None;
        let Some(item) = self.item() else {
            self.reviewed = None;
            return;
        };
        let revision = item.revision.clone();
        if item.available_action() == Some("follow_up") {
            let id = item.id.clone();
            self.drafts.entry(id).or_default();
        }
        self.reviewed = Some(revision);
    }

    fn confirming(&self, item: &Item) -> bool {
        self.confirming_stop
            .as_ref()
            .is_some_and(|(id, revision)| item.id == *id && item.revision == *revision)
    }

    fn actionable(&self, id: &str, revision: &str) -> Option<&Item> {
        self.item().filter(|item| {
            item.id == id
                && item.revision == revision
                && self.reviewed.as_deref() == Some(revision)
                && !self.receipts.get(id).is_some_and(|r| r.blocks(revision))
        })
    }

    fn update(&mut self, result: Result<Feed, String>) {
        // Never substitute another item if the one under review disappeared.
        if let Ok(feed) = &result {
            self.work.observe(feed);
        } else {
            self.work.reset();
        }
        self.feed = Some(result);
        if !self
            .item()
            .is_some_and(|i| can_stop(i) && self.confirming(i))
        {
            self.confirming_stop = None;
        }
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
        if !visible || self.tab != Tab::Machines {
            self.close_machine();
        }
        let w = &mut self.workspace;
        let was_visible = std::mem::replace(&mut w.visible, visible);
        w.confirming_stop = None;
        w.more = false;
        w.clearing = false;
        let machines = self.tab == Tab::Machines;
        if w.machines != machines {
            w.machines = machines;
            w.inspected = None;
            w.review();
        }
        if self.tab == Tab::Home {
            w.select_home_item();
        }
        if self.preview {
            return;
        }
        if !visible && !was_visible {
            return;
        }
        if !visible || !self.settings.first_run_complete {
            w.activity.stop = None;
            w.feed = None;
            return;
        }
        if w.activity.stop.is_none() {
            let closed = w.activity.start();
            let epoch = w.activity.epoch;
            self.emit(UiAction::WatchActivity { epoch, closed });
            if self.tab != Tab::History {
                self.emit(UiAction::RefreshHistory);
            }
        } else if matches!(self.tab, Tab::Home | Tab::Activity) {
            self.emit(UiAction::RefreshHistory);
        }
        if self.workspace.machines && self.workspace.inventory.stop.is_none() {
            self.watch_machine();
        }
    }

    fn request_stop(&mut self, id: &str, revision: &str) {
        let w = &mut self.workspace;
        if !self.preview && w.actionable(id, revision).is_some_and(can_stop) {
            w.confirming_stop = Some((id.into(), revision.into()));
        }
    }

    fn respond(&mut self, id: &str, revision: &str, reply: Reply<'_>) {
        if self.preview
            || !(matches!(self.tab, Tab::Activity | Tab::Machines)
                || (self.tab == Tab::Home
                    && matches!(reply, Reply::Answer(_))
                    && self.mercury.recording.is_none()))
        {
            return;
        }
        let w = &mut self.workspace;
        let Some(item) = w.actionable(id, revision) else {
            return;
        };
        let (action, text) = match (item.available_action(), reply) {
            (Some("answer"), Reply::Answer(answer)) if item.choices.iter().any(|c| c == answer) => {
                ("answer", answer)
            }
            (Some("follow_up"), Reply::FollowUp) => {
                let Some(edit) = w.drafts.get(id) else { return };
                ("follow_up", edit.text.as_str())
            }
            (Some("stop"), Reply::Stop) if w.confirming(item) => ("stop", "stop"),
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
        w.confirming_stop = None;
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
pub(crate) fn watch(app: AppHandle<SettingsState>, epoch: u64, mut closed: oneshot::Receiver<()>) {
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = &mut closed => (),
            _ = async {
                    forward(feed::subscribe(), Feed::clone, move |result| {
                        app.update_if(move |s, _| {
                            if !s.workspace.activity.current(epoch) { return false; }
                            let mut result = result;
                            if let Ok(feed) = &mut result {
                                let hidden = &s.settings.dismissed_activity;
                                if !hidden.is_empty() {
                                    feed.items.retain(|i| !dismissible(i) || !hidden.contains(&result_key(i)));
                                }
                            }
                            s.workspace.update(result);
                            if s.tab == Tab::Home {
                                s.workspace.select_home_item();
                            }
                            true
                        });
                    }).await;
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

fn elapsed(item: &Item) -> Option<u64> {
    (item.updated_ms != 0)
        .then(|| haste_core::storage::now_unix_ms().saturating_sub(item.updated_ms) / 1000)
}

fn dismissible(item: &Item) -> bool {
    matches!(section(item), 2 | 3)
}

fn result_key(item: &Item) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::new()
        .chain_update(&item.id)
        .chain_update([0])
        .chain_update(&item.revision)
        .finalize()
        .into()
}

impl SettingsState {
    // Only remove the exact results the user saw, never a later turn with the same ID.
    fn dismiss_results(&mut self, keys: &[[u8; 32]]) {
        let w = &mut self.workspace;
        w.clearing = false;
        w.more = false;
        if self.tab != Tab::Activity || self.preview {
            return;
        }
        let Some(Ok(feed)) = &mut w.feed else { return };
        let hidden = &mut self.settings.dismissed_activity;
        let before = hidden.len();
        feed.items.retain(|item| {
            if !dismissible(item) {
                return true;
            }
            let key = result_key(item);
            if !keys.contains(&key) {
                return true;
            }
            hidden.push(key);
            if w.selected.as_deref() == Some(&item.id) {
                w.selected = None;
            }
            false
        });
        if hidden.len() != before {
            hidden.drain(..hidden.len().saturating_sub(512));
            if w.selected.is_none() {
                w.review();
            }
            self.save();
        }
    }
}

impl Workspace {
    pub(crate) fn playback_result(
        &mut self,
        id: String,
        result: Option<haste_core::error::Result<String>>,
    ) {
        let note = result.map_or_else(
            || Err("Could not check playback.".into()),
            |result| result.map_err(|e| e.message),
        );
        self.playback.insert(id, Some(note));
    }

    pub(crate) fn sample_history(state: &mut SettingsState, long: bool) {
        history::sample(state, long);
    }
}

fn section(item: &Item) -> usize {
    match item.state.as_str() {
        "waiting" => 0,
        "working" => 1,
        "finished" | "cancelled" | "failed" => 3,
        "idle" => 4,
        _ => 2,
    }
}
