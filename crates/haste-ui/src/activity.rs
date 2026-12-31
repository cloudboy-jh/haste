//! Only Machines subscribes to the process inventory. Drafts and selection
//! outlive the window's subscriptions; an agent answer never does.
mod cards;
#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
pub(crate) use work::home::{current_task, home_decision, home_target};

pub(crate) fn this_computer() -> &'static str {
    if cfg!(windows) {
        "This PC"
    } else {
        "This Mac"
    }
}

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
    #[cfg(target_os = "macos")]
    history: history::History,
    work: work::Review,
    search: Option<TextEdit>,
    filtering: bool,
    filter: Option<usize>,
    more: bool,
    dismiss_error: Option<String>,
    pub(crate) links: HashMap<String, String>,
    playback: HashMap<String, Option<Result<String, String>>>,
    activity: Subscription,
    inventory: Subscription,
    reading: Subscription,
    answer: Option<Answer>,
    feed: Option<Result<Feed, String>>,
    app_icons: HashMap<String, Option<rune::Pixels>>,
    machine: Dashboard,
    machines: bool,
    current: Option<work::home::Current>,
    selected: Option<String>,
    inspected: Option<String>,
    reviewed: Option<String>,
    confirming_stop: Option<(String, String)>,
    open_error: Option<String>,
    drafts: HashMap<String, TextEdit>,
    receipts: HashMap<String, Receipt>,
}

fn agent_result(item: &Item) -> bool {
    // A Compi terminal pane has no timestamp or native thread, even if the
    // process in it happens to be OMP.
    item.state == "finished"
        && (item.source == "OMP" || (item.source == "Compi" && item.updated_ms != 0))
}

// One transient value for the open detail pane. Rune can reuse its storage on
// redraws, including the elapsed-time ticks. No text goes into the feed or receipts.
struct Answer {
    turn: [u8; 32],
    text: Option<std::rc::Rc<str>>,
}

pub struct AnswerRequest {
    id: String,
    revision: String,
    epoch: u64,
    closed: oneshot::Receiver<()>,
}

impl AnswerRequest {
    pub(crate) fn run(self, app: AppHandle<SettingsState>) {
        tokio::spawn(async move {
            let text = tokio::select! {
                biased;
                _ = self.closed => return,
                result = feed::answer(&self.id, &self.revision) => result.ok(),
            };
            app.update_if(move |s, _| s.workspace.receive_answer(self.epoch, text));
        });
    }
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
        if let Some(current) = &self.current {
            return current.id.as_deref();
        }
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

    // Choose once, never while filtering or because new work arrived ahead
    // of the selection. An explicit dismissal can advance past the hidden rows.
    fn first_task(&self, hidden: &[[u8; 32]]) -> Option<String> {
        self.snapshot()?
            .items
            .iter()
            .filter(|i| section(i) != 4 && (hidden.is_empty() || !hidden.contains(&result_key(i))))
            .min_by_key(|i| {
                let actionable = i.available_action().is_some()
                    && !self
                        .receipts
                        .get(&i.id)
                        .is_some_and(|r| r.blocks(&i.revision));
                (!actionable, section(i).min(2))
            })
            .map(|i| i.id.clone())
    }

    fn ensure_selection(&mut self) {
        if !self.machines && self.current.is_none() && self.selected.is_none() {
            if let Some(id) = self.first_task(&[]) {
                self.select(Some(id));
            }
        }
    }

    fn select_presented(&mut self, id: &str, revision: &str) {
        self.select(Some(id.into()));
        // The source may have changed between pointer down and release.
        if self.reviewed.as_deref() != Some(revision) {
            self.reviewed = None;
        }
    }

    fn clear_answer(&mut self) {
        self.reading.stop = None;
        self.answer = None;
    }

    fn retain_current_answer(&mut self) {
        if let Some(answer) = &self.answer {
            if !self
                .item()
                .is_some_and(|i| agent_result(i) && result_key(i) == answer.turn)
            {
                self.clear_answer();
            }
        }
    }

    fn receive_answer(&mut self, epoch: u64, text: Option<String>) -> bool {
        // Leaving and reopening the very same turn invalidates a queued
        // delivery too. Matching the id and revision alone wouldn't catch it.
        if !self.reading.current(epoch) {
            return false;
        }
        self.reading.stop = None;
        self.answer.as_mut().unwrap().text = text.map(Into::into);
        true
    }

    fn review(&mut self) {
        self.retain_current_answer();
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
        let previous_state = self.item().map(section);
        self.feed = Some(result);
        self.retain_current_answer();
        self.ensure_selection();
        // The selected receipt can arrive after the user's click. Present its
        // first real controls immediately, but never re-arm a changed question.
        if self.item().is_some_and(|i| {
            self.reviewed.is_none()
                || (i.source == "Haste" && previous_state.is_some_and(|state| state != section(i)))
        }) {
            self.review();
        }
        if !self
            .item()
            .is_some_and(|i| can_stop(i) && self.confirming(i))
        {
            self.confirming_stop = None;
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
        let machines = self.tab == Tab::Machines;
        if !visible
            || !self.settings.first_run_complete
            || !matches!(self.tab, Tab::Activity | Tab::Machines)
            || w.machines != machines
        {
            w.clear_answer();
        }
        let left_task = self.tab != Tab::Home && w.current.take().is_some();
        if w.machines != machines || left_task {
            w.machines = machines;
            w.inspected = None;
            w.review();
        }
        if self.tab == Tab::Activity {
            w.ensure_selection();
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
            w.app_icons.clear();
            return;
        }
        if w.activity.stop.is_none() {
            let closed = w.activity.start();
            let epoch = w.activity.epoch;
            self.emit(UiAction::WatchActivity { epoch, closed });
            if self.tab != Tab::History {
                self.refresh_history();
            }
        } else if matches!(self.tab, Tab::Home | Tab::Activity) {
            self.refresh_history();
        }
        if self.workspace.machines && self.workspace.inventory.stop.is_none() {
            self.watch_machine();
        }
    }

    // Called by the mounted review, not by selection or the feed subscription:
    // both can change while another page (or no window at all) is showing.
    fn read_answer(&mut self) {
        if self.preview
            || !matches!(self.tab, Tab::Activity | Tab::Machines)
            || self.remote_machine()
        {
            return;
        }
        let w = &mut self.workspace;
        if !w.visible || w.answer.is_some() {
            return;
        }
        let Some(item) = w.item().filter(|i| agent_result(i)) else {
            return;
        };
        let (id, revision) = (item.id.clone(), item.revision.clone());
        w.answer = Some(Answer {
            turn: result_key(item),
            text: None,
        });
        let closed = w.reading.start();
        let epoch = w.reading.epoch;
        self.emit(UiAction::ReadAnswer(AnswerRequest {
            id,
            revision,
            epoch,
            closed,
        }));
    }

    fn request_stop(&mut self, id: &str, revision: &str) {
        let w = &mut self.workspace;
        if !self.preview && w.actionable(id, revision).is_some_and(can_stop) {
            w.confirming_stop = Some((id.into(), revision.into()));
        }
    }

    fn reviewing_task(&self) -> bool {
        !self.preview
            && (matches!(self.tab, Tab::Activity | Tab::Machines)
                || (self.tab == Tab::Home
                    && self.workspace.current.is_some()
                    && self.mercury.recording.is_none()))
    }

    fn respond(&mut self, id: &str, revision: &str, reply: Reply<'_>) {
        if !self.reviewing_task() {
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

fn local_results(feed: &Feed) -> impl Iterator<Item = (&str, &str)> {
    feed.items
        .iter()
        .filter(|item| item.source == "Haste" && is_result(item))
        .map(|item| (item.id.as_str(), item.revision.as_str()))
}

// App discovery belongs to Machines. Activity only looks up known local logos
// named by the feed, once per visible subscription and off the UI thread.
#[cfg(target_os = "macos")]
fn load_icons(
    s: &mut SettingsState,
    feed: &Feed,
    epoch: u64,
    app: AppHandle<SettingsState>,
    runtime: tokio::runtime::Handle,
) {
    for name in feed.items.iter().filter_map(panes::app_target) {
        if s.workspace.app_icons.contains_key(name) {
            continue;
        }
        s.workspace.app_icons.insert(name.to_owned(), None);
        let name = name.to_owned();
        let excluded = s.settings.excluded_apps.clone();
        let target = app.clone();
        runtime.spawn_blocking(move || {
            let Some(icon) = machine::known_icon(&name, &excluded) else {
                return;
            };
            target.update_if(move |s, _| {
                if !s.workspace.activity.current(epoch) || s.settings.excluded_apps != excluded {
                    return false;
                }
                s.workspace.app_icons.insert(name, Some(icon));
                true
            });
        });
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
                forward(feed::subscribe(), feed::desktop, move |result| {
                    #[cfg(target_os = "macos")]
                    let (runtime, target) = (tokio::runtime::Handle::current(), app.clone());
                    app.update_if(move |s, _| {
                        if !s.workspace.activity.current(epoch) { return false; }
                        if let Ok(feed) = &result {
                            if s.workspace.snapshot().is_some_and(|previous| {
                                local_results(previous).ne(local_results(feed))
                            }) {
                                s.refresh_history();
                            }
                            #[cfg(target_os = "macos")]
                            load_icons(s, feed, epoch, target, runtime);
                        }
                        s.workspace.update(result);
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

fn is_result(item: &Item) -> bool {
    matches!(
        item.state.as_str(),
        "finished" | "cancelled" | "failed" | "unknown"
    )
}

fn result_key(item: &Item) -> [u8; 32] {
    feed::claim_key(&item.id, &item.revision)
}

impl SettingsState {
    // Capture only the revisions shown when the user clicked. The shared feed
    // owns persistence and removal; hiding work never dispatches a reply.
    fn dismiss_activity(&mut self, keys: &[[u8; 32]], results_only: bool) {
        if self.preview || self.tab != Tab::Activity {
            return;
        }
        let w = &mut self.workspace;
        let Some(feed) = w.snapshot() else { return };
        let mut shown = Vec::new();
        let mut close = false;
        for item in &feed.items {
            let selected = w.id() == Some(&item.id);
            if (results_only && !is_result(item)) || (!results_only && !selected) {
                continue;
            }
            let key = result_key(item);
            if keys.contains(&key) {
                shown.push(key);
                close |= selected;
            }
        }
        if shown.is_empty() {
            return;
        }
        if close {
            w.select(w.first_task(&shown));
        }
        w.dismiss_error = None;
        self.emit(UiAction::DismissActivity(shown));
    }
}

pub(crate) fn dismiss(app: AppHandle<SettingsState>, keys: Vec<[u8; 32]>) {
    tokio::task::spawn_blocking(move || {
        if let Err(message) = feed::dismiss(keys) {
            app.update_if(move |s, _| {
                s.workspace.dismiss_error = Some(message);
                true
            });
        }
    });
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

    #[cfg(target_os = "macos")]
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
