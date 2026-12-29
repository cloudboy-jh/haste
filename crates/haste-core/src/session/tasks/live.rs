//! The session actor is the only writer. A receipt alone never grants control.
//! Keep titles and native approval text out of the shared Activity stream.
use super::*;
use crate::daemon::feed::{Item, CHANGED};

const STALE: &str = "This task changed. Review it again in Activity.";
const PLAN: [&str; 2] = ["No, cancel", "Yes, run plan"];
const APPROVAL: [&str; 2] = ["Deny", "Approve"];

struct Current {
    id: String,
    revision: String,
    plan: bool,
    view: TaskView,
}

#[derive(Default)]
struct Registry {
    rows: Vec<Current>,
    actor: Option<mpsc::WeakUnboundedSender<Update>>,
}

static REGISTRY: std::sync::LazyLock<Mutex<Registry>> = std::sync::LazyLock::new(Default::default);

impl Tasks {
    pub(in crate::session) fn publish(
        &self,
        views: &[TaskView],
        tx: &mpsc::UnboundedSender<Update>,
    ) {
        let mut registry = REGISTRY.lock().unwrap();
        if registry.rows.is_empty() && self.live.is_empty() {
            return;
        }
        registry.rows.clear();
        for (task, view) in self.live.iter().zip(views) {
            let Some(ticket) = task.receipt.activity_id() else {
                continue;
            };
            let mode = if view.stopping {
                "stopping"
            } else if !view.choices.is_empty() {
                "choice"
            } else if view.approval.is_some() {
                "approval"
            } else if view.paused {
                "paused"
            } else {
                "running"
            };
            registry.rows.push(Current {
                id: format!("haste:{ticket}"),
                revision: format!("{}-{mode}", view.id),
                plan: task.pending().is_some_and(|a| a.plan),
                view: view.clone(),
            });
        }
        registry.actor = Some(tx.downgrade());
        CHANGED.notify_one();
    }

    pub(super) fn act(&mut self, request: Control) -> bool {
        if request.reply.is_closed() {
            return false;
        }
        let accepted = self
            .live
            .iter_mut()
            .find(|t| t.id == request.id && !t.cancel.is_cancelled())
            .is_some_and(|task| match request.decision {
                Some(index) if task.pending().is_some() => {
                    if matches!(
                        task.pending().map(|a| &a.response),
                        Some(Response::Choice(_, _))
                    ) {
                        task.choose(index)
                    } else {
                        index < 2 && task.decide(index == 1)
                    }
                }
                None if task.pending().is_none() => {
                    task.stop();
                    true
                }
                _ => false,
            });
        if accepted && self.armed.is_some_and(|r| r.id == request.id) {
            self.armed = None;
        }
        let _ = request.reply.send(accepted);
        accepted
    }
}

#[cfg(windows)]
pub(crate) fn host_tasks() -> Vec<crate::daemon::host::Task> {
    REGISTRY
        .lock()
        .unwrap()
        .rows
        .iter()
        .map(|row| crate::daemon::host::Task {
            id: row.id.clone(),
            revision: row.revision.clone(),
            waiting: row.view.approval.is_some() && !row.view.stopping,
            stopping: row.view.stopping,
            paused: row.view.paused,
        })
        .collect()
}

pub(crate) fn task_id(id: u64) -> Option<String> {
    REGISTRY
        .lock()
        .unwrap()
        .rows
        .iter()
        .find(|row| row.view.id == id)
        .map(|row| row.id.clone())
}

pub(crate) fn decorate(items: &mut [Item]) {
    let registry = REGISTRY.lock().unwrap();
    for item in items.iter_mut().filter(|i| i.source == "Haste") {
        if let Some(row) = registry
            .rows
            .iter()
            .find(|r| r.id == item.id && r.revision == item.revision)
        {
            item.title.clone_from(&row.view.title);
            if !row.view.choices.is_empty() {
                item.action = Some("answer".into());
                item.choices.clone_from(&row.view.choices);
            }
            item.detail
                .clone_from(row.view.approval.as_ref().unwrap_or(&row.view.activity));
        }
    }
}

// Folder names, account identifiers and device codes are transient. Keep them
// out of the public daemon snapshot and obtain them only for a live review.
pub(crate) fn shared_choice(item: &Item) -> Option<Item> {
    if item.source != "Haste" || !item.revision.ends_with("-choice") || item.state != "waiting" {
        return None;
    }
    let registry = REGISTRY.lock().unwrap();
    let row = registry.rows.iter().find(|row| {
        row.plan
            && row.id == item.id
            && row.revision == item.revision
            && !row.view.stopping
            && !row.view.choices.is_empty()
    })?;
    let mut choice = item.clone();
    choice.detail.clone_from(row.view.approval.as_ref()?);
    choice.action = Some("answer".into());
    choice.choices.clone_from(&row.view.choices);
    Some(choice)
}

impl Current {
    fn choices(&self) -> [&'static str; 2] {
        if self.plan {
            PLAN
        } else {
            APPROVAL
        }
    }

    fn project(&self, item: &mut Item) {
        item.revision.clone_from(&self.revision);
        if let Some(action) = self.view.approval.as_ref().filter(|_| !self.view.stopping) {
            item.state = "waiting".into();
            if !self.view.choices.is_empty() {
                item.detail = if cfg!(windows) {
                    "Review on your PC.".into()
                } else {
                    "Review on your Mac.".into()
                };
                return;
            }
            item.action = Some("answer".into());
            item.choices = self.choices().map(String::from).into();
            item.detail = if self.plan {
                action.clone()
            } else {
                if cfg!(windows) {
                    "Review on your PC.".into()
                } else {
                    "Review on your Mac.".into()
                }
            };
        } else {
            item.state = "working".into();
            if self.view.stopping {
                item.detail = "Stopping…".into();
            } else {
                item.action = Some("stop".into());
                if self.view.paused {
                    item.detail = "Paused".into();
                }
            }
        }
    }

    fn control(&self, action: &str, text: &str, reply: oneshot::Sender<bool>) -> Option<Control> {
        if self.view.stopping {
            return None;
        }
        let decision = match (action, self.view.approval.is_some()) {
            ("answer", true) if !self.view.choices.is_empty() => {
                Some(self.view.choices.iter().position(|s| s == text)?)
            }
            ("answer", true) => Some(self.choices().iter().position(|s| *s == text)?),
            ("stop", false) if text == "stop" => None,
            _ => return None,
        };
        Some(Control {
            id: self.view.id,
            decision,
            reply,
        })
    }
}

pub(crate) fn project(item: &mut Item) {
    let registry = REGISTRY.lock().unwrap();
    if let Some(row) = registry.rows.iter().find(|row| row.id == item.id) {
        row.project(item);
    }
}

pub(in crate::session) struct Control {
    pub(super) id: u64,
    pub(super) decision: Option<usize>,
    pub(super) reply: oneshot::Sender<bool>,
}

pub(crate) async fn respond(
    id: &str,
    revision: &str,
    action: &str,
    text: &str,
) -> Result<String, String> {
    if action == "answer" && !crate::platform::workspace::interactive() {
        return Err("Unlock your Mac before approving work.".into());
    }
    let (reply, result) = oneshot::channel();
    {
        let registry = REGISTRY.lock().unwrap();
        let row = registry
            .rows
            .iter()
            .find(|row| row.id == id && row.revision == revision)
            .ok_or(STALE)?;
        let control = row.control(action, text, reply).ok_or(STALE)?;
        let tx = registry
            .actor
            .as_ref()
            .and_then(|tx| tx.upgrade())
            .ok_or(STALE)?;
        tx.send(Update::Control(control)).map_err(|_| STALE)?;
    }
    match result.await {
        Ok(true) => Ok(if action == "stop" {
            "Stop requested."
        } else {
            "Decision sent."
        }
        .into()),
        Ok(false) => Err(STALE.into()),
        Err(_) => Err("unknown: Check the task on your Mac before sending again.".into()),
    }
}
