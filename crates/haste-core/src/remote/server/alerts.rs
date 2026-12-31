//! The paired Mac owns the watch, not the phone connection. Dropping the
//! monitor cancels queued and in-flight sends without touching the work.
mod live;
#[cfg(test)]
mod tests;
use super::{activity, now, Result, Server, Store};
use crate::daemon::feed::{Feed, Item};
use crate::remote::push::{Category, Payload, Progress, Provider, SendError};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::time::Duration;
use uuid::Uuid;

pub(super) const VERSION: u32 = 1;
pub(super) const LIVE_VERSION: u32 = 1;
const UNAVAILABLE: &str = "Push alerts unavailable. Check the Haste push key on your Mac.";
const EXPIRED: &str = "Push registration expired. Reopen Haste on your iPhone.";
const LIMIT: usize = 32;

fn opaque(trust: &[u8; 32], fields: &[&str]) -> String {
    let mut hash = Sha256::new().chain_update(trust);
    for field in fields {
        hash.update([0]);
        hash.update(field.as_bytes());
    }
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

pub(super) fn reference(trust: &[u8; 32], machine: &str, item: &Item) -> String {
    opaque(trust, &[machine, &item.id, &item.revision, &item.state])
}

fn valid_token(token: &str) -> bool {
    (32..=512).contains(&token.len())
        && token.len().is_multiple_of(2)
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Server {
    pub(super) fn activity_access(&self) -> bool {
        self.status.enabled && self.status.device.as_ref().is_some_and(|d| d.activity)
    }

    pub(super) async fn restore_alerts(&mut self) -> Result<()> {
        let trust = self.trust.ok_or(EXPIRED)?;
        if let Some(token) = self.store.registered_token(&trust).await? {
            self.start_alerts(trust, token, false).await?;
        }
        Ok(())
    }

    async fn start_alerts(&mut self, trust: [u8; 32], token: String, register: bool) -> Result<()> {
        if !valid_token(&token) {
            return Err(EXPIRED);
        }
        if let Some(monitor) = self.alerts.as_mut() {
            if monitor.token != token {
                if let Err(error) = self.store.register_token(&trust, &token).await {
                    self.end_alerts();
                    self.store.stop_alerts()?;
                    return Err(error);
                }
                // ActivityKit tokens are independent of the device token.
                if monitor.sending.as_ref().is_some_and(|d| d.live.is_none()) {
                    monitor.sending = None;
                }
                monitor.token = token;
            }
            return Ok(());
        }
        let provider = Provider::load()
            .await
            .map_err(|_| UNAVAILABLE)?
            .ok_or(UNAVAILABLE)?;
        if register {
            self.store.register_token(&trust, &token).await?;
        }
        let watches = self.store.watches()?;
        let mut updates = (self.subscribe_activity)();
        if updates.borrow().is_some() {
            updates.mark_changed();
        }
        self.alerts = Some(Monitor {
            updates,
            token,
            provider,
            direct: self.status.device.as_ref().is_some_and(|d| d.direct),
            plans: self.review_plans(),
            live: HashMap::new(),
            sending: None,
            tracker: Tracker::new(trust, watches),
        });
        Ok(())
    }

    pub(super) fn end_alerts(&mut self) {
        if let Some(mut monitor) = self.alerts.take() {
            monitor.sending = None;
            // Revoke synchronously. Only a blank dismissal can outlive access.
            for watch in monitor.live.values() {
                let end = monitor
                    .provider
                    .send(&watch.token, Payload::Live(&Progress::unavailable()));
                tokio::spawn(async move {
                    let _ = end.await;
                });
            }
        }
    }

    pub(super) async fn register_alerts(
        &mut self,
        version: u32,
        token: String,
        live_ids: &[String],
    ) -> Value {
        let result = if version != VERSION {
            Err("Update Haste on both devices to use push alerts.")
        } else if token.is_empty() {
            self.end_alerts();
            self.store.clear_token().await
        } else if !self.activity_access() {
            Err("Enable View Activity on your Mac for push alerts.")
        } else if let Some(trust) = self.trust {
            self.start_alerts(trust, token, true).await
        } else {
            Err(EXPIRED)
        };
        if result.is_ok() {
            if let Some(monitor) = &mut self.alerts {
                monitor.reconcile(live_ids);
            }
        }
        json!({"type":"push", "pushVersion":VERSION, "enabled":result.is_ok() && self.alerts.is_some(), "message":result.err()})
    }

    pub(super) fn watch_workers(&mut self, version: u32, work: &str, revision: &str) -> Result<()> {
        if version != VERSION || !self.activity_access() {
            return Err(activity::UNAVAILABLE);
        }
        let watch = self
            .activity
            .as_ref()
            .ok_or(activity::UNAVAILABLE)?
            .worker_watch(work, revision)?;
        let monitor = self.alerts.as_mut().ok_or("Turn on push alerts first.")?;
        monitor.tracker.watch(&self.store, work, watch)
    }
}

pub(in crate::remote::server) type Watches = HashMap<String, Workers>;

#[derive(Serialize, Deserialize)]
pub(super) struct Workers {
    expires: u64,
    runs: Vec<[u8; 32]>,
}

impl Workers {
    pub(super) fn new(item: &Item) -> Result<Self> {
        const INVALID: &str = "These workers aren't available to watch. Refresh Activity.";
        if item.state != "working" || item.source == "Haste" {
            return Err(INVALID);
        }
        let mut runs = Vec::new();
        for worker in item.workers.iter().filter(|w| w.state == "working") {
            let key = Sha256::digest(worker.run.as_deref().ok_or(INVALID)?.as_bytes()).into();
            if runs.contains(&key) || runs.len() >= LIMIT {
                return Err(INVALID);
            }
            runs.push(key);
        }
        if runs.is_empty() {
            return Err(INVALID);
        }
        Ok(Self {
            runs,
            expires: now() + 86400,
        })
    }

    // A missing worker, a reused display name or an idle pane isn't proof.
    fn finished(&self, item: &Item) -> bool {
        self.runs.iter().all(|run| {
            item.workers.iter().any(|worker| {
                matches!(worker.state.as_str(), "finished" | "failed" | "cancelled")
                    && worker
                        .run
                        .as_ref()
                        .is_some_and(|id| Sha256::digest(id.as_bytes()).as_slice() == run)
            })
        })
    }
}

struct Notice {
    id: String,
    reference: String,
    group: String,
    category: Category,
}

impl Notice {
    fn payload(&self, direct: bool, plans: bool) -> Payload<'_> {
        let category = match (direct, self.category) {
            (_, Category::Plan) if !direct || !plans => Category::Mac,
            (false, Category::FollowUp) => Category::Finished,
            (false, Category::Question) => Category::Mac,
            _ => self.category,
        };
        Payload::Alert {
            reference: &self.reference,
            group: &self.group,
            category,
        }
    }
}

struct Seen {
    state: String,
    revision: String,
    followed: bool,
    question: Option<[u8; 32]>,
}

fn question(item: &Item) -> Option<[u8; 32]> {
    if item.state != "waiting" || item.action.as_deref() != Some("answer") {
        return None;
    }
    let mut hash = Sha256::new().chain_update(item.detail.as_bytes());
    // A new plan can have the same wording as its predecessor. Replace the
    // previous notification so its buttons address the new revision. Other
    // sources can rotate revisions on progress alone and must remain quiet.
    if activity::is_plan(item) {
        hash.update([0]);
        hash.update(item.revision.as_bytes());
    }
    for choice in &item.choices {
        hash.update([0]);
        hash.update(choice.as_bytes());
    }
    Some(hash.finalize().into())
}

struct Tracker {
    trust: [u8; 32],
    previous: HashMap<String, Seen>,
    started: Option<u64>,
    watches: Watches,
    queue: VecDeque<Notice>,
}

impl Tracker {
    fn new(trust: [u8; 32], watches: Watches) -> Self {
        Self {
            trust,
            previous: HashMap::new(),
            started: None,
            watches,
            queue: VecDeque::new(),
        }
    }

    fn watch(&mut self, store: &Store, id: &str, workers: Workers) -> Result<()> {
        let key = opaque(&self.trust, &[id]);
        if self.watches.len() >= LIMIT && !self.watches.contains_key(&key) {
            return Err("Too many worker alerts. Wait for a group to finish.");
        }
        let old = self.watches.insert(key.clone(), workers);
        if let Err(error) = store.save_watches(&self.watches) {
            if let Some(old) = old {
                self.watches.insert(key, old);
            } else {
                self.watches.remove(&key);
            }
            return Err(error);
        }
        Ok(())
    }

    fn followed(&mut self, id: &str, revision: &str) {
        if let Some(old) = self.previous.get_mut(id) {
            if old.revision == revision {
                old.followed = true;
            }
        }
    }

    fn observe(&mut self, store: &Store, feed: &Feed) -> Result<()> {
        let current = now();
        let before = self.watches.len();
        self.watches.retain(|_, watch| watch.expires > current);
        self.queue.retain(|n| {
            feed.items.iter().any(|item| {
                item.id == n.id && reference(&self.trust, &feed.machine, item) == n.reference
            })
        });
        let mut next = HashMap::with_capacity(feed.items.len());
        for item in &feed.items {
            let last = self.previous.get(&item.id);
            let changed = last.is_none_or(|old| old.state != item.state);
            // A quick follow-up can finish entirely between feed reads. Only
            // treat revision churn as a new result after a confirmed send.
            let followed = last.is_some_and(|old| old.followed && old.revision != item.revision);
            let recent = self.started.is_some_and(|start| item.updated_ms > start);
            let question = question(item);
            let notify = self.started.is_some()
                && match item.state.as_str() {
                    "waiting" => {
                        changed
                            || (question.is_some()
                                && last.is_some_and(|old| old.question != question))
                    }
                    "failed" => changed && (last.is_some() || recent),
                    "finished" => {
                        followed
                            || (changed
                                && (last.is_some_and(|old| {
                                    matches!(old.state.as_str(), "working" | "waiting")
                                }) || (recent && item.source != "Haste")))
                    }
                    _ => false,
                };
            let mut milestone = false;
            if !self.watches.is_empty() {
                let key = opaque(&self.trust, &[&item.id]);
                if let Some(watch) = self.watches.get(&key) {
                    milestone = item.state == "working" && watch.finished(item);
                    if milestone
                        || matches!(
                            item.state.as_str(),
                            "finished" | "cancelled" | "failed" | "idle"
                        )
                    {
                        self.watches.remove(&key);
                    }
                }
            }
            if (notify || milestone) && self.queue.len() < LIMIT {
                self.queue.push_back(Notice {
                    id: item.id.clone(),
                    reference: reference(&self.trust, &feed.machine, item),
                    group: opaque(&self.trust, &[&feed.machine, &item.id]),
                    category: match item.state.as_str() {
                        "waiting" if activity::is_plan(item) => Category::Plan,
                        "waiting" if item.source == "Haste" => Category::Mac,
                        "waiting" if question.is_some() => Category::Question,
                        "waiting" => Category::Mac,
                        "failed" => Category::Failed,
                        "finished" if item.action.as_deref() == Some("follow_up") => {
                            Category::FollowUp
                        }
                        "finished" => Category::Finished,
                        _ => Category::Workers,
                    },
                });
            }
            next.insert(
                item.id.clone(),
                Seen {
                    state: item.state.clone(),
                    revision: item.revision.clone(),
                    followed: last.is_some_and(|old| old.followed) && !followed && !changed,
                    question,
                },
            );
        }
        self.previous = next;
        self.started.get_or_insert_with(crate::storage::now_unix_ms);
        if before != self.watches.len() {
            store.save_watches(&self.watches)?;
        }
        Ok(())
    }
}

struct Delivery {
    live: Option<(Uuid, bool)>,
    plan: bool,
    result: BoxFuture<'static, std::result::Result<(), SendError>>,
}

pub(super) struct Monitor {
    updates: activity::Updates,
    token: String,
    tracker: Tracker,
    direct: bool,
    plans: bool,
    live: HashMap<Uuid, live::Watch>,
    provider: Provider,
    sending: Option<Delivery>,
}

impl Monitor {
    pub(super) fn followed(&mut self, id: &str, revision: &str) {
        self.tracker.followed(id, revision);
        crate::daemon::feed::CHANGED.notify_one();
    }

    pub(super) fn set_direct(&mut self, direct: bool) {
        if !direct && self.sending.as_ref().is_some_and(|d| d.live.is_none()) {
            self.sending = None;
        }
        self.direct = direct;
    }

    // Strict policy can change without a feed revision. Withdraw only plan
    // controls; a tracked task remains available for read-only review.
    fn set_plans(&mut self, allowed: bool) {
        let plans = self.direct && allowed;
        if self.plans == plans {
            return;
        }
        self.plans = plans;
        if !plans && self.sending.as_ref().is_some_and(|d| d.plan) {
            self.sending = None;
        }
        if !self.live.is_empty() {
            self.updates.mark_changed();
        }
    }

    // Keep the HTTP future across select! cancellations. A slow network never
    // blocks a phone request or prevents the owner from revoking this grant.
    pub(super) async fn next(&mut self, store: &mut Store, plans: bool) -> Result<()> {
        self.set_plans(plans);
        let mut delay = None;
        if self.sending.is_none() && matches!(self.updates.has_changed(), Ok(false)) {
            let current = now();
            if let Some((id, watch)) = self.live.iter_mut().min_by_key(|(_, watch)| watch.due()) {
                if watch.due() <= current {
                    watch.dispatch(current);
                    self.sending = Some(Delivery {
                        live: Some((*id, watch.state.terminal())),
                        plan: watch.state.plan,
                        result: Box::pin(
                            self.provider
                                .send(&watch.token, Payload::Live(&watch.state)),
                        ),
                    });
                } else {
                    delay = Some(Duration::from_secs(watch.due() - current));
                }
            }
            while self.sending.is_none() {
                let Some(notice) = self.tracker.queue.pop_front() else {
                    break;
                };
                if store.reserve_alert(&notice.reference)? {
                    self.sending = Some(Delivery {
                        live: None,
                        plan: self.plans && notice.category == Category::Plan,
                        result: Box::pin(
                            self.provider
                                .send(&self.token, notice.payload(self.direct, self.plans)),
                        ),
                    });
                }
            }
        }
        tokio::select! {
            biased;
            changed = self.updates.changed() => {
                changed.map_err(|_| activity::UNAVAILABLE)?;
                let update = self.updates.borrow_and_update();
                let feed = update.as_ref().and_then(|value| value.as_ref().ok());
                for watch in self.live.values_mut() {
                    watch.observe(&self.tracker.trust, feed, now(), self.plans);
                }
                if let Some(feed) = feed {
                    self.tracker.observe(store, feed)?;
                } else {
                    self.tracker.queue.clear();
                }
            }
            result = async { self.sending.as_mut().unwrap().result.as_mut().await }, if self.sending.is_some() => {
                let target = self.sending.take().unwrap().live;
                if let Some((id, terminal)) = target {
                    if terminal || result == Err(SendError::InvalidToken) {
                        self.live.remove(&id);
                    }
                } else if result == Err(SendError::InvalidToken) {
                    store.clear_token().await?;
                    return Err(EXPIRED);
                }
                if result == Err(SendError::Unavailable) {
                    eprintln!("Haste: Apple didn't confirm delivery. Check Activity on your Mac.");
                }
            }
            _ = async { tokio::time::sleep(delay.unwrap()).await }, if delay.is_some() => (),
        }
        Ok(())
    }
}
