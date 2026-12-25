//! The paired Mac owns the watch, not the phone connection. Dropping the
//! monitor cancels queued and in-flight sends without touching the work.
#[cfg(test)]
mod tests;
use super::{activity, now, Result, Server, Store};
use crate::daemon::feed::{Feed, Item};
use crate::remote::push::{Provider, SendError};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::Arc;

pub(super) const VERSION: u32 = 1;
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

fn reference(trust: &[u8; 32], machine: &str, item: &Item) -> String {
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
        if self.alerts.as_ref().is_some_and(|m| *m.token == token) {
            return Ok(());
        }
        self.alerts = None;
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
            token: token.into(),
            provider: Some(provider),
            sending: None,
            tracker: Tracker::new(trust, watches),
        });
        Ok(())
    }

    pub(super) async fn register_alerts(&mut self, version: u32, token: String) -> Value {
        let result = if version != VERSION {
            Err("Update Haste on both devices to use push alerts.")
        } else if token.is_empty() {
            self.alerts = None;
            self.store.clear_token().await
        } else if !self.activity_access() {
            Err("Enable View Activity on your Mac for push alerts.")
        } else if let Some(trust) = self.trust {
            self.start_alerts(trust, token, true).await
        } else {
            Err(EXPIRED)
        };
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
    collapse: String,
}

struct Seen {
    state: String,
    question: Option<[u8; 32]>,
}

fn question(item: &Item) -> Option<[u8; 32]> {
    if item.state != "waiting" || item.action.as_deref() != Some("answer") {
        return None;
    }
    let mut hash = Sha256::new().chain_update(item.detail.as_bytes());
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
                        changed
                            && (last.is_some_and(|old| {
                                matches!(old.state.as_str(), "working" | "waiting")
                            }) || (recent && item.source != "Haste"))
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
                    collapse: opaque(&self.trust, &[&feed.machine, &item.id]),
                });
            }
            next.insert(
                item.id.clone(),
                Seen {
                    state: item.state.clone(),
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

type Delivery = BoxFuture<'static, (Provider, std::result::Result<(), SendError>)>;

pub(super) struct Monitor {
    updates: activity::Updates,
    token: Arc<str>,
    tracker: Tracker,
    provider: Option<Provider>,
    sending: Option<Delivery>,
}

impl Monitor {
    // Keep the HTTP future across select! cancellations. A slow network never
    // blocks a phone request or prevents the owner from revoking this grant.
    pub(super) async fn next(&mut self, store: &mut Store) -> Result<()> {
        if self.sending.is_none() && matches!(self.updates.has_changed(), Ok(false)) {
            while let Some(notice) = self.tracker.queue.pop_front() {
                if !store.reserve_alert(&notice.reference)? {
                    continue;
                }
                let token = self.token.clone();
                let mut provider = self.provider.take().unwrap();
                self.sending = Some(Box::pin(async move {
                    let result = provider
                        .send(&token, &notice.reference, &notice.collapse)
                        .await;
                    (provider, result)
                }));
                break;
            }
        }
        tokio::select! {
            biased;
            changed = self.updates.changed() => {
                changed.map_err(|_| activity::UNAVAILABLE)?;
                let update = self.updates.borrow_and_update();
                if let Some(Ok(feed)) = update.as_ref() {
                    self.tracker.observe(store, feed)?;
                } else {
                    self.tracker.queue.clear();
                }
            }
            (provider, result) = async { self.sending.as_mut().unwrap().await }, if self.sending.is_some() => {
                self.sending = None;
                self.provider = Some(provider);
                match result {
                    Ok(()) => (),
                    Err(SendError::InvalidToken) => {
                        store.clear_token().await?;
                        return Err(EXPIRED);
                    }
                    Err(SendError::Unavailable) => eprintln!("Haste: Apple didn't confirm delivery. Check Activity on your Mac."),
                }
            }
        }
        Ok(())
    }
}
