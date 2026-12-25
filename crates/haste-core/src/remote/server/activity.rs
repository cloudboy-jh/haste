//! Per-connection projection of the owner's latest snapshot. A phone can only
//! address a control exposed by its own current, negotiated subscription.
use super::{Outcome, Peer, Result};
use crate::daemon::feed::{Feed, Item};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{sleep_until, Instant};

pub(super) const VERSION: u32 = 1;
pub(super) const UNAVAILABLE: &str = "Activity is unavailable. Check your Mac.";
const STALE: &str = "This item changed or is no longer available. Review Activity on your Mac.";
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
    pub(super) async fn execute(self, respond: Respond) -> Outcome {
        match respond(self.work, self.revision, self.action, self.text).await {
            // Keep only a status, not a copy of the reply or native tool output.
            Ok(_) => Outcome::Verified("Accepted by the source.".into()),
            Err(error) if error.starts_with("unknown:") => Outcome::Unknown(
                "The source didn’t confirm. Check the original session before sending again."
                    .into(),
            ),
            Err(_) => {
                Outcome::Blocked("The source couldn’t accept this reply. Check your Mac.".into())
            }
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_text(text: &str) -> bool {
    text.len() <= 4096 && !text.trim().is_empty() && !text.contains('\0')
}

fn action(item: &Item) -> Option<&str> {
    if !valid_id(&item.id) || !valid_id(&item.revision) {
        return None;
    }
    match item.action.as_deref() {
        Some("follow_up") if matches!(item.state.as_str(), "idle" | "finished") => {
            Some("follow_up")
        }
        Some("answer")
            if item.state == "waiting"
                && !item.choices.is_empty()
                && item.choices.iter().all(|choice| valid_text(choice)) =>
        {
            Some("answer")
        }
        _ => None,
    }
}

fn project(item: &Item, direct: bool) -> Value {
    let action = if direct { action(item) } else { None };
    let (detail, choices): (&str, &[String]) = if action == Some("answer") {
        (&item.detail, &item.choices)
    } else if item.action.as_deref() == Some("answer")
        || (!direct && item.source != "Haste" && item.state == "waiting")
    {
        ("Check the original session on your Mac.", &[])
    } else {
        (&item.detail, &[])
    };
    json!({
        "id":item.id, "revision":item.revision, "title":item.title, "source":item.source,
        "harness":item.harness, "model":item.model, "project":item.project, "state":item.state,
        "detail":detail, "updated_ms":item.updated_ms, "workers":item.workers,
        "action":action, "choices":choices,
    })
}

pub(super) struct Subscription {
    updates: Updates,
    heartbeat: Instant,
    visible: bool,
}

impl Subscription {
    pub(super) fn new(mut updates: Updates) -> Self {
        // The owner may already have a snapshot when a new viewer joins.
        if updates.borrow().is_some() {
            updates.mark_changed();
        }
        Self {
            updates,
            heartbeat: Instant::now() + HEARTBEAT,
            visible: false,
        }
    }

    pub(super) async fn next(&mut self) -> bool {
        tokio::select! {
            biased;
            _ = self.updates.changed() => (),
            _ = sleep_until(self.heartbeat) => (),
        }
        self.updates.has_changed().is_ok()
    }

    // Never hold a watch lock over a socket write or queue intermediate frames.
    pub(super) fn snapshot(&mut self, direct: bool) -> Result<Vec<u8>> {
        self.heartbeat = Instant::now() + HEARTBEAT;
        self.visible = false;
        let update = self.updates.borrow_and_update();
        let Some(Ok(feed)) = update.as_ref() else {
            return Err(UNAVAILABLE);
        };
        let mut frame = json!({"type":"activity", "activityVersion":VERSION, "feed":{
            "machine":feed.machine, "sources":feed.sources, "unavailable":feed.unavailable,
        }});
        frame["feed"]["items"] = Value::Array(
            feed.items
                .iter()
                .map(|item| project(item, direct))
                .collect(),
        );
        let bytes =
            Peer::encode(frame).ok_or("Activity is too large to display. Check your Mac.")?;
        self.visible = true;
        Ok(bytes)
    }

    pub(super) fn worker_watch(&self, id: &str, revision: &str) -> Result<super::alerts::Workers> {
        if !self.visible || !matches!(self.updates.has_changed(), Ok(false)) {
            return Err(STALE);
        }
        let update = self.updates.borrow();
        let Some(Ok(feed)) = update.as_ref() else {
            return Err(STALE);
        };
        let item = feed
            .items
            .iter()
            .find(|item| item.id == id && item.revision == revision)
            .filter(|_| !update.has_changed())
            .ok_or(STALE)?;
        super::alerts::Workers::new(item)
    }

    pub(super) fn preflight(&self, direction: &Direction) -> Result<()> {
        if direction.automatic
            || direction.version.is_some_and(|v| v != VERSION)
            || !matches!(direction.action.as_str(), "answer" | "follow_up")
            || !valid_id(&direction.work)
            || !valid_id(&direction.revision)
            || !valid_text(&direction.text)
        {
            return Err(
                "Invalid Activity reply. Review the item and send an explicit answer or follow-up.",
            );
        }
        if !self.visible || !matches!(self.updates.has_changed(), Ok(false)) {
            return Err(STALE);
        }
        let update = self.updates.borrow();
        let Some(Ok(feed)) = update.as_ref() else {
            return Err(STALE);
        };
        let Some(item) = feed.items.iter().find(|item| item.id == direction.work) else {
            return Err(STALE);
        };
        if update.has_changed()
            || item.revision != direction.revision
            || action(item) != Some(direction.action.as_str())
            || (direction.action == "answer" && !item.choices.contains(&direction.text))
        {
            return Err(STALE);
        }
        Ok(())
    }
}
