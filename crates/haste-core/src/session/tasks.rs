use super::*;
use crate::overlay::{SettingsPage, TaskView};
use std::future::poll_fn;
use std::task::Poll;
use tokio::sync::watch;

/// AgentRun writes to this proxy, never to the shared pill. In particular a
/// worker's terminal state must not replace another task or live microphone.
struct TaskOverlay {
    run: u64,
    updates: mpsc::UnboundedSender<Update>,
    desktop: Arc<dyn Overlay>,
}

pub(super) enum Update {
    Activity(u64, PillState),
    Cursor(u64, i64, i64),
    Click(u64, i64, i64),
}

impl Overlay for TaskOverlay {
    fn set(&self, state: PillState) {
        if matches!(state, PillState::Thinking | PillState::ToolRunning { .. }) {
            let _ = self.updates.send(Update::Activity(self.run, state));
        }
    }

    fn open_settings(&self, page: SettingsPage) -> Result<()> {
        self.desktop.open_settings(page)
    }

    fn cursor_to(&self, x: i64, y: i64) {
        let _ = self.updates.send(Update::Cursor(self.run, x, y));
    }

    fn cursor_click(&self, x: i64, y: i64) {
        let _ = self.updates.send(Update::Click(self.run, x, y));
    }
}

struct Approval {
    action: String,
    respond: oneshot::Sender<bool>,
}

/// A voice reply is bound at arm time, not looked up by selection at key-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reply {
    pub(super) id: u64,
    pub(super) answering: bool,
}

struct Task {
    run: u64,
    // Opaque UI capability. Rotate whenever a different question is asked,
    // even if its text is identical, so a queued click cannot authorize it.
    id: u64,
    transcript: Option<String>,
    target_window: String,
    model: String,
    started_at: Instant,
    voice_warm: Option<bool>,
    artifacts: Arc<Mutex<DevArtifacts>>,
    steer: mpsc::UnboundedSender<SteerMsg>,
    pause: watch::Sender<bool>,
    cancel: CancellationToken,
    events: mpsc::UnboundedReceiver<RunEvent>,
    approval: Option<Approval>,
    state: PillState,
}

impl Task {
    fn pending(&self) -> Option<&Approval> {
        self.approval.as_ref().filter(|a| !a.respond.is_closed())
    }

    fn decide(&mut self, yes: bool) -> bool {
        let Some(approval) = self.approval.take() else {
            return false;
        };
        self.state = PillState::Thinking;
        approval.respond.send(yes).is_ok()
    }

    fn stop(&mut self) {
        self.cancel.cancel();
        self.decide(false);
        self.pause.send_replace(false);
    }

    fn reply(&self) -> Reply {
        Reply {
            id: self.id,
            answering: self.pending().is_some(),
        }
    }

    fn direct(&mut self, reply: Reply, text: String) -> bool {
        if self.cancel.is_cancelled() || self.reply() != reply {
            return false;
        }
        if reply.answering {
            if let Some(yes) = parse_decision(&text) {
                return self.decide(yes);
            }
        }
        if is_cancel_phrase(&text) {
            self.stop();
            return true;
        }
        // Queue the instruction before withdrawing approval. Dispatch gives
        // steering priority when both channels become ready together.
        if self.steer.send(SteerMsg::Steer(text)).is_err() {
            return false;
        }
        self.approval = None;
        self.state = PillState::Thinking;
        true
    }

    fn activity(&self, armed: Option<Reply>) -> String {
        if self.cancel.is_cancelled() {
            "Stopping…".into()
        } else if armed == Some(self.reply()) {
            "Ready for voice direction".into()
        } else if self.pending().is_some() {
            "Needs approval".into()
        } else if *self.pause.borrow() {
            "Paused".into()
        } else {
            self.state.line()
        }
    }

    fn into_entry(
        self,
        outcome: RunOutcome,
        steps: Vec<String>,
        first: Option<Instant>,
    ) -> HistoryEntry {
        let status = outcome.status_label().to_owned();
        let summary = outcome.summary_text();
        let artifacts = match outcome {
            RunOutcome::Done { artifacts, .. } => artifacts,
            _ => self
                .artifacts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        };
        let sensitive = self.transcript.is_none()
            || steps.iter().any(|step| mentions_clipboard(step))
            || artifacts
                .report
                .attempts
                .iter()
                .any(|a| mentions_clipboard(&a.action));
        let first_action = first.map(|t| t.saturating_duration_since(self.started_at));
        if let (Some(elapsed), Some(warm)) = (first_action, self.voice_warm) {
            crate::timing::record_voice(crate::timing::Metric::FirstAction, elapsed, warm);
        }
        let mut entry = HistoryEntry {
            id: format!("{}-{}", HistoryEntry::new_id(), self.run),
            timestamp_unix_ms: now_unix_ms(),
            transcript: self.transcript.unwrap_or_default(),
            target_window: self.target_window,
            model: if artifacts.report.local_calls > 0
                && artifacts.report.local_calls == artifacts.report.model_calls
            {
                "Local model".into()
            } else {
                self.model
            },
            status,
            summary,
            first_action_ms: first_action.map(|elapsed| elapsed.as_millis() as u64),
            duration_ms: self.started_at.elapsed().as_millis() as u64,
            steps,
            artifacts,
        };
        if sensitive {
            entry.transcript = "Clipboard action".into();
            entry.summary = "Clipboard contents not saved".into();
            entry.target_window.clear();
            entry.steps.clear();
            // Attempt counters contain no arguments, page text or results.
            entry.artifacts = DevArtifacts {
                report: entry.artifacts.report,
                ..DevArtifacts::default()
            };
        }
        entry
    }
}

// All direct clipboard commands name the clipboard. Redact even if
// cancelled before dispatch; tool/attempt names cover indirect commands.
fn mentions_clipboard(text: &str) -> bool {
    text.as_bytes()
        .windows(b"clipboard".len())
        .any(|word| word.eq_ignore_ascii_case(b"clipboard"))
}

#[derive(Default)]
pub(super) struct Tasks {
    live: Vec<Task>,
    serial: u64,
    selected: Option<u64>,
    armed: Option<Reply>,
}

impl Tasks {
    pub(super) fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub(super) fn has_room(&self, settings: &Settings) -> bool {
        self.live.len() < settings.max_tasks.clamp(1, 16) as usize
    }

    pub(super) fn start(
        &mut self,
        deps: &SessionDeps,
        updates: mpsc::UnboundedSender<Update>,
        transcript: String,
        context: WindowContext,
        started_at: Instant,
        voice_warm: Option<bool>,
    ) -> Result<(), Failure> {
        let config = {
            let settings = deps.settings.read().unwrap();
            if !self.has_room(&settings) {
                return Err(Failure::TaskLimit);
            }
            settings.limits.to_run_config()
        };
        self.serial += 1;
        let id = self.serial;
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let (steer, commands) = mpsc::unbounded_channel();
        let (pause, paused) = watch::channel(false);
        let cancel = CancellationToken::new();
        let (tx, events) = mpsc::unbounded_channel();
        let visible = (!mentions_clipboard(&transcript)).then(|| transcript.clone());
        let target_window = if visible.is_some() {
            context.summary()
        } else {
            String::new()
        };
        let run = AgentRun::new(
            deps.model.read().unwrap().clone(),
            deps.tools.for_task(artifacts.clone()),
            deps.gate.clone(),
            Arc::new(TaskOverlay {
                run: id,
                updates,
                desktop: deps.overlay.clone(),
            }),
            config,
            transcript,
            context,
            RunChannels {
                steer: commands,
                events: tx,
                cancel: cancel.clone(),
            },
        )
        .with_artifacts(artifacts.clone())
        .with_pause(paused);
        self.live.push(Task {
            run: id,
            id,
            transcript: visible,
            target_window,
            model: run.model_id().to_owned(),
            started_at,
            voice_warm,
            artifacts,
            steer,
            pause,
            cancel,
            events,
            approval: None,
            state: PillState::Thinking,
        });
        self.selected = Some(id);
        tokio::spawn(run.run());
        Ok(())
    }

    /// Poll at most 16 independent channels. Finished is sent after cleanup;
    /// a panic closes just this channel and still releases its task slot.
    pub(super) async fn next(&mut self) -> (u64, RunEvent) {
        poll_fn(|cx| {
            for task in &mut self.live {
                if let Poll::Ready(event) = task.events.poll_recv(cx) {
                    return Poll::Ready((
                        task.run,
                        event.unwrap_or_else(|| RunEvent::Finished {
                            outcome: RunOutcome::Error {
                                message: "Task ended unexpectedly".into(),
                            },
                            steps: Vec::new(),
                            first_action: None,
                        }),
                    ));
                }
            }
            Poll::Pending
        })
        .await
    }

    pub(super) fn event(
        &mut self,
        run: u64,
        event: RunEvent,
        history: &HistoryStore,
    ) -> Option<PillState> {
        match event {
            RunEvent::NeedsApproval { action, respond } => self.ask(run, action, respond),
            RunEvent::Finished {
                outcome,
                steps,
                first_action,
            } => {
                let task = self.remove(run)?;
                let mut terminal = self.is_empty().then(|| outcome.pill());
                let entry = task.into_entry(outcome, steps, first_action);
                if let Some(PillState::Error { message } | PillState::Stuck { note: message }) =
                    &mut terminal
                {
                    use std::fmt::Write;
                    for attempt in &entry.artifacts.report.attempts {
                        let _ = write!(
                            message,
                            "\n{} via {}: {}/{} · {} ms · {}",
                            attempt.action,
                            attempt.strategy,
                            attempt.completed,
                            attempt.requested,
                            attempt.ms,
                            attempt.code
                        );
                    }
                }
                if let Err(error) = history.append(&entry) {
                    eprintln!("Haste: could not save task history: {}", error.message);
                }
                return terminal;
            }
        }
        None
    }

    fn ask(&mut self, run: u64, action: String, respond: oneshot::Sender<bool>) {
        let Some(task) = self.live.iter_mut().find(|task| task.run == run) else {
            return;
        };
        if task.cancel.is_cancelled() || respond.is_closed() {
            let _ = respond.send(false);
            return;
        }
        self.serial += 1;
        task.id = self.serial;
        task.approval = Some(Approval { action, respond });
    }

    fn remove(&mut self, run: u64) -> Option<Task> {
        let index = self.live.iter().position(|t| t.run == run)?;
        let task = self.live.remove(index);
        if self.selected == Some(run) {
            self.selected = self
                .live
                .iter()
                .max_by_key(|t| {
                    (
                        !t.cancel.is_cancelled(),
                        t.pending().is_some(),
                        !*t.pause.borrow(),
                    )
                })
                .map(|t| t.run);
        }
        Some(task)
    }

    pub(super) fn update(
        &mut self,
        update: Update,
        overlay: &dyn Overlay,
        foreground: bool,
    ) -> bool {
        match update {
            Update::Activity(run, state) => {
                if let Some(task) = self.live.iter_mut().find(|t| t.run == run) {
                    task.state = state;
                    return true;
                }
            }
            Update::Cursor(run, x, y) if foreground && self.selected == Some(run) => {
                overlay.cursor_to(x, y)
            }
            Update::Click(run, x, y) if foreground && self.selected == Some(run) => {
                overlay.cursor_click(x, y)
            }
            _ => {}
        }
        false
    }

    pub(super) fn views(&self) -> Vec<TaskView> {
        self.live
            .iter()
            .map(|task| TaskView {
                id: task.id,
                title: task
                    .transcript
                    .as_deref()
                    .unwrap_or("Clipboard action")
                    .to_owned(),
                activity: task.activity(self.armed),
                approval: task.pending().map(|a| a.action.clone()),
                paused: *task.pause.borrow(),
                selected: self.selected == Some(task.run),
            })
            .collect()
    }

    pub(super) fn pill(&self, settings: &Settings) -> Option<PillState> {
        let task = self.live.iter().find(|t| self.selected == Some(t.run))?;
        if task.cancel.is_cancelled() {
            return Some(PillState::ToolRunning {
                tool: "stop".into(),
                activity: "Stopping…".into(),
            });
        }
        if self.armed == Some(task.reply()) {
            let key = crate::hotkey::shortcut_label(settings.command_hotkey());
            let gesture = if settings.tap_to_talk { "Tap" } else { "Hold" };
            return Some(PillState::ToolRunning {
                tool: "steer".into(),
                activity: format!("{gesture} {key} to steer"),
            });
        }
        if let Some(approval) = task.pending() {
            return Some(PillState::NeedsApproval {
                action: approval.action.clone(),
            });
        }
        if *task.pause.borrow() {
            return Some(PillState::ToolRunning {
                tool: "pause".into(),
                activity: "Paused".into(),
            });
        }
        Some(task.state.clone())
    }

    pub(super) fn take_reply(&mut self) -> Option<Reply> {
        self.armed.take()
    }

    pub(super) fn direct(&mut self, reply: Reply, text: String) -> Result<(), Failure> {
        let accepted = self
            .live
            .iter_mut()
            .find(|task| task.id == reply.id)
            .is_some_and(|task| task.direct(reply, text));
        if accepted {
            Ok(())
        } else {
            Err(Failure::ReplyChanged)
        }
    }

    pub(super) fn command(&mut self, command: SessionCommand) {
        use SessionCommand::*;
        let id = match command {
            Select(id) | SteerTask(id) | Pause(id, _) | StopTask(id) | Decide(id, _) => id,
            _ => return,
        };
        let Some(task) = self
            .live
            .iter_mut()
            .find(|t| t.id == id && !t.cancel.is_cancelled())
        else {
            return;
        };
        match command {
            Select(_) => {
                self.selected = Some(task.run);
                self.armed = None;
            }
            SteerTask(_) => {
                self.selected = Some(task.run);
                self.armed = Some(task.reply());
            }
            Pause(_, paused) => {
                task.pause.send_replace(paused);
            }
            StopTask(_) => task.stop(),
            Decide(_, yes) => {
                if self.armed == Some(task.reply()) {
                    self.armed = None;
                }
                task.decide(yes);
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn cancel_all(&mut self) {
        self.armed = None;
        for task in &mut self.live {
            task.stop();
        }
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

#[cfg(test)]
mod tests;
