//! Per-connection projection of the owner's latest snapshot. A phone can only
//! address a control exposed by its own current, negotiated subscription.
use super::{Outcome, Peer, Result};
use crate::daemon::feed::{self, Feed, Item};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{sleep_until, Instant};

pub(super) const VERSION: u32 = 1;
pub(super) const UNAVAILABLE: &str = "Activity is unavailable. Check the connected computer.";
const STALE: &str = "This item changed or is no longer available. Review Activity again.";
const HEARTBEAT: Duration = Duration::from_secs(8);

pub(super) type Updates = watch::Receiver<Option<Result<Feed, String>>>;
pub(super) type Respond =
    fn(String, String, String, String) -> BoxFuture<'static, Result<String, String>>;

pub(super) fn message(message: &str) -> Value {
    json!({"type":"activity", "activityVersion":VERSION, "message":message})
}

#[derive(Deserialize)]
pub(super) struct Direction {
    work: String,
    revision: String,
    action: String,
    text: String,
    #[serde(default)]
    automatic: bool,
    #[serde(rename = "activityVersion")]
    version: Option<u32>,
}

impl Direction {
    #[cfg(target_os = "macos")]
    pub(super) fn follow_up(&self) -> Option<(String, String)> {
        (self.action == "follow_up").then(|| (self.work.clone(), self.revision.clone()))
    }

    pub(super) async fn execute(self, respond: Respond, keys: Vec<[u8; 32]>) -> Outcome {
        if !keys.is_empty() {
            return match tokio::task::spawn_blocking(move || feed::dismiss(keys)).await {
                Ok(Ok(())) => Outcome::Verified("Activity updated. History kept.".into()),
                _ => Outcome::Unknown("Check Activity on the connected computer.".into()),
            };
        }
        let stop = self.action == "stop";
        let local = self.work.starts_with("haste:");
        let request = respond(self.work, self.revision, self.action, self.text);
        let Ok(outcome) = tokio::time::timeout(Duration::from_secs(30), request).await else {
            return Outcome::Unknown("Check the original task before sending again.".into());
        };
        match outcome {
            // Keep only a status, not a copy of the reply or native tool output.
            Ok(_) if stop && local => Outcome::Verified("Haste accepted the stop request.".into()),
            Ok(_) if stop => Outcome::Verified("OMP accepted the stop request.".into()),
            Ok(_) => Outcome::Verified("Accepted by the source.".into()),
            Err(error) if error.starts_with("unknown:") => Outcome::Unknown(
                "The source didn’t confirm. Check the original session before sending again."
                    .into(),
            ),
            Err(_) => Outcome::Blocked(
                "The source couldn’t accept this request. Check the original session.".into(),
            ),
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_text(text: &str) -> bool {
    text.len() <= 4096 && !text.trim().is_empty() && !text.contains('\0')
}

pub(super) fn is_plan(item: &Item) -> bool {
    item.source == "Haste"
        && item.state == "waiting"
        && item.action.as_deref() == Some("answer")
        && item.choices == ["No, cancel", "Yes, run plan"]
}

fn action(item: &Item, plans: bool) -> Option<&str> {
    if item.source == "Haste"
        && item.state == "waiting"
        && !(plans && (is_plan(item) || item.revision.ends_with("-choice")))
    {
        return None;
    }
    if !valid_id(&item.id) || !valid_id(&item.revision) {
        return None;
    }
    item.available_action()
        .filter(|_| item.choices.iter().all(|choice| valid_text(choice)))
}

fn project(item: &Item, direct: bool, plans: bool) -> Value {
    let choice = if direct && plans {
        crate::session::live::shared_choice(item)
    } else {
        None
    };
    let item = choice.as_ref().unwrap_or(item);
    let action = if direct { action(item, plans) } else { None };
    let (detail, choices): (&str, &[String]) = if action == Some("answer") {
        (&item.detail, &item.choices)
    } else if item.action.as_deref() == Some("answer")
        || (!direct && item.source != "Haste" && item.state == "waiting")
    {
        ("Check the original session on the computer.", &[])
    } else {
        (&item.detail, &[])
    };
    json!({
        "id":item.id, "revision":item.revision, "title":item.title, "source":item.source,
        "harness":item.harness, "model":item.model, "project":item.project, "state":item.state,
        "detail":detail, "updated_ms":item.updated_ms, "workers":item.workers,
        "evidence":item.evidence, "action":action, "choices":choices,
    })
}

// Never displace a decision or a task to fit file labels. Only Activity gets
// these, in the same priority order as its rows, not the history projection.
fn attach_files(frame: &mut Value, items: &[Item]) {
    if !items
        .iter()
        .any(|i| i.evidence.as_ref().is_some_and(|e| !e.files.is_empty()))
    {
        return;
    }
    let mut size = 0;
    struct Counter<'a>(&'a mut usize);
    impl std::io::Write for Counter<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            *self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    if serde_json::to_writer(Counter(&mut size), &frame).is_err() {
        return;
    }
    // 32 bytes for the protocol version; each row has at most a 96-byte
    // unescaped name, a bool and two seven-digit counts.
    let mut room = super::transport::REPLY_LIMIT.saturating_sub(size + 32);
    for (index, item) in items.iter().enumerate() {
        let Some(e) = &item.evidence else { continue };
        let count = e.files.len().min(room.saturating_sub(32) / 168);
        if count == 0 {
            continue;
        }
        let report = &mut frame["feed"]["items"][index]["evidence"];
        report["files"] = json!(&e.files[..count]);
        if e.more_files || count < e.files.len() {
            report["more_files"] = true.into();
        }
        room -= 32 + count * 168;
    }
}

#[derive(Deserialize)]
pub(super) struct AnswerTarget {
    id: String,
    work: String,
    revision: String,
}

impl AnswerTarget {
    pub(super) fn frame(self, text: Option<String>) -> Value {
        let mut frame = json!({"type":"agent_answer", "activityVersion":VERSION});
        frame["id"] = self.id.into();
        frame["work"] = self.work.into();
        frame["revision"] = self.revision.into();
        frame["text"] = text.into();
        frame
    }

    fn visible(&self, subscription: &Subscription) -> bool {
        subscription.current(&self.work, &self.revision, |_, item| {
            Ok(item.state == "finished"
                && item.harness != "Terminal"
                // Compi pane reports have no turn timestamp, even if the
                // program identifies itself as a known agent.
                && (item.source == "OMP" || (item.source == "Compi" && item.updated_ms > 0)))
        }) == Ok(true)
    }
}

pub(super) enum Event {
    Snapshot(bool),
    Answer(Value),
}

pub(super) type AnswerRead = BoxFuture<'static, (AnswerTarget, Option<String>)>;

pub(super) fn read_answer(target: AnswerTarget) -> AnswerRead {
    Box::pin(async move {
        let text = tokio::time::timeout(
            Duration::from_secs(5),
            feed::answer(&target.work, &target.revision),
        )
        .await
        .ok()
        .and_then(Result::ok);
        (target, text)
    })
}

pub(super) struct Subscription {
    updates: Updates,
    answer: Option<AnswerRead>,
    heartbeat: Instant,
    visible: bool,
    file_names: bool,
    #[cfg(windows)]
    omp_replies: bool,
    direct: bool,
    plans: bool,
}

impl Subscription {
    pub(super) fn new(
        mut updates: Updates,
        file_names: bool,
        #[cfg(windows)] omp_replies: bool,
    ) -> Self {
        // The owner may already have a snapshot when a new viewer joins.
        if updates.borrow().is_some() {
            updates.mark_changed();
        }
        Self {
            updates,
            answer: None,
            heartbeat: Instant::now() + HEARTBEAT,
            visible: false,
            file_names,
            #[cfg(windows)]
            omp_replies,
            direct: false,
            plans: false,
        }
    }

    // One selection per connection. Replacing the selection, unwatching or
    // disconnecting drops the read, even if a source is still responding.
    pub(super) fn read_answer(
        &mut self,
        target: AnswerTarget,
        read: fn(AnswerTarget) -> AnswerRead,
    ) -> Option<Value> {
        self.answer = None;
        if uuid::Uuid::parse_str(&target.id).is_err()
            || !valid_id(&target.work)
            || !valid_id(&target.revision)
            || !target.visible(self)
        {
            return Some(target.frame(None));
        }
        self.answer = Some(read(target));
        None
    }

    pub(super) async fn next(&mut self) -> Event {
        tokio::select! {
            biased;
            _ = self.updates.changed() => (),
            _ = sleep_until(self.heartbeat) => (),
            (target, text) = async { self.answer.as_mut().unwrap().await }, if self.answer.is_some() => {
                self.answer = None;
                let text = text.filter(|_| target.visible(self));
                return Event::Answer(target.frame(text));
            }
        }
        Event::Snapshot(self.updates.has_changed().is_ok())
    }

    // Never hold a watch lock over a socket write or queue intermediate frames.
    pub(super) fn snapshot(&mut self, direct: bool, plans: bool) -> Result<Vec<u8>> {
        self.heartbeat = Instant::now() + HEARTBEAT;
        self.visible = false;
        let update = self.updates.borrow_and_update();
        let Some(Ok(feed)) = update.as_ref() else {
            return Err(UNAVAILABLE);
        };
        let mut frame = json!({"type":"activity", "activityVersion":VERSION, "feed":{
            "machine":feed.machine, "sources":feed.sources, "unavailable":feed.unavailable,
            "cleanup":direct,
        }});
        frame["feed"]["items"] = Value::Array(
            feed.items
                .iter()
                .map(|item| {
                    #[cfg(windows)]
                    let direct = direct && (item.source != "OMP" || self.omp_replies);
                    project(item, direct, plans)
                })
                .collect(),
        );
        // Never resolve a direction against this list, even with Direct Work.
        frame["feed"]["history"] = Value::Array(
            feed.history
                .iter()
                .filter(|item| item.is_result())
                .map(|item| project(item, false, false))
                .collect(),
        );
        if self.file_names {
            attach_files(&mut frame, &feed.items);
        }
        let bytes = Peer::encode(frame)
            .ok_or("Activity is too large to display. Check the connected computer.")?;
        self.visible = true;
        self.direct = direct;
        self.plans = plans;
        Ok(bytes)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn updates(&self) -> Updates {
        self.updates.clone()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn worker_watch(&self, id: &str, revision: &str) -> Result<super::alerts::Workers> {
        self.current(id, revision, |_, item| super::alerts::Workers::new(item))
    }

    pub(super) fn current<T>(
        &self,
        id: &str,
        revision: &str,
        f: impl FnOnce(&str, &Item) -> Result<T>,
    ) -> Result<T> {
        if !self.visible || !matches!(self.updates.has_changed(), Ok(false)) {
            return Err(STALE);
        }
        let update = self.updates.borrow();
        let Some(Ok(feed)) = update.as_ref() else {
            return Err(STALE);
        };
        let mut candidates = feed.items.iter().filter(|item| item.id == id);
        let item = candidates.next().ok_or(STALE)?;
        if update.has_changed() || item.revision != revision || candidates.next().is_some() {
            return Err(STALE);
        }
        f(&feed.machine, item)
    }

    pub(super) fn preflight(&self, direction: &Direction, plans: bool) -> Result<Vec<[u8; 32]>> {
        if !self.direct
            || direction.automatic
            || direction.version.is_some_and(|v| v != VERSION)
            || !matches!(
                direction.action.as_str(),
                "answer" | "follow_up" | "stop" | "dismiss" | "clear"
            )
            || !valid_id(&direction.work)
            || !valid_id(&direction.revision)
            || !valid_text(&direction.text)
        {
            return Err(
                "Invalid Activity request. Review the item and choose an available action.",
            );
        }
        // Resolve every key against the visible subscription before submitting
        // one atomic change. Never clear an unseen or newer turn.
        if direction.action == "clear" {
            let targets: Vec<(&str, &str)> =
                serde_json::from_str(&direction.text).map_err(|_| STALE)?;
            if targets.first() != Some(&(direction.work.as_str(), direction.revision.as_str())) {
                return Err(STALE);
            }
            return targets
                .into_iter()
                .map(|(id, revision)| {
                    self.current(id, revision, |_, item| {
                        if !item.is_result() {
                            return Err(STALE);
                        }
                        Ok(feed::claim_key(id, revision))
                    })
                })
                .collect();
        }
        self.current(&direction.work, &direction.revision, |_, item| {
            if direction.action == "dismiss" && direction.text == "dismiss" {
                return Ok(vec![feed::claim_key(&item.id, &item.revision)]);
            }
            #[cfg(windows)]
            if item.source == "OMP" && !self.omp_replies {
                return Err(STALE);
            }
            let choice = if self.plans && plans {
                crate::session::live::shared_choice(item)
            } else {
                None
            };
            let item = choice.as_ref().unwrap_or(item);
            if action(item, self.plans && plans).is_none()
                || !feed::matches(
                    item,
                    &direction.revision,
                    &direction.action,
                    &direction.text,
                )
            {
                return Err(STALE);
            }
            Ok(Vec::new())
        })
    }
}
