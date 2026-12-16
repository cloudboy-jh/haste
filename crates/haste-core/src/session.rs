//! The session: hotkey press → embedded Parakeet STT → live pill shimmer +
//! streaming words → transcript routing, plus steering / approvals / kill and
//! automatic History + clipboard artifact export.

use crate::agent::gate::SafetyGate;
use crate::agent::model::ModelClient;
use crate::agent::run::{AgentRun, RunChannels, RunConfig, RunEvent, RunOutcome, SteerMsg};
use crate::agent::tools::ToolRegistry;
use crate::clipboard;
use crate::context::{self, WindowContext};
use crate::error::Result;
use crate::hotkey::HotkeyEvent;
use crate::overlay::{Overlay, PillState};
use crate::storage::{now_unix_ms, DevArtifacts, HistoryEntry, HistoryStore, Settings};
use crate::voice::{StopOutcome, VoiceEngine, VoiceUpdate};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Grace after key-up before a tap is sent; a second press inside it locks
/// recording on (double-tap).
pub const GRACE_MS: u64 = 320;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Listening,
    TapPending,
    Locked,
    Steering,
    Answering,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ev {
    Down,
    Up,
    Kill,
    Timer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    Initial,
    Steer,
    Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Start,
    Stop(StopKind),
    LockNow,
    CancelAll,
}

/// Optional UI commands from the pinned pill / tray (Stop, Approve, Deny,
/// Simulate press for dev testing).
#[derive(Debug)]
pub enum SessionCommand {
    Cancel,
    Approve(bool),
    SimulateUtterance(String),
}

/// Pure press machine. `task_running` and `approval_pending` describe the
/// world at the moment of the event: the same hotkey answers an approval,
/// steers a running task, or starts a new one.
#[derive(Debug)]
pub struct Machine {
    pub mode: Mode,
    pub deadline: Option<Instant>,
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    pub fn new() -> Self {
        Self {
            mode: Mode::Idle,
            deadline: None,
        }
    }

    pub fn on(
        &mut self,
        ev: Ev,
        now: Instant,
        task_running: bool,
        approval_pending: bool,
    ) -> Vec<Act> {
        use Act::*;
        use Ev::*;
        use Mode::*;
        let mut acts = Vec::new();
        match (self.mode, ev) {
            (_, Kill) => {
                self.deadline = None;
                if self.mode != Idle {
                    acts.push(CancelAll);
                }
                self.mode = Idle;
            }
            (Idle, Down) => {
                self.mode = if approval_pending {
                    Answering
                } else if task_running {
                    Steering
                } else {
                    Listening
                };
                acts.push(Start);
            }
            (Idle, Up) | (Idle, Timer) => {}
            (Listening, Down) => {}
            (Listening, Up) => {
                self.mode = TapPending;
                self.deadline = Some(now + Duration::from_millis(GRACE_MS));
            }
            (Listening, Timer) => {}
            (TapPending, Down) => {
                self.mode = Locked;
                self.deadline = None;
                acts.push(LockNow);
            }
            (TapPending, Up) => {}
            (TapPending, Timer) => {
                self.deadline = None;
                self.mode = Idle;
                acts.push(Stop(if task_running {
                    StopKind::Steer
                } else {
                    StopKind::Initial
                }));
            }
            (Locked, Down) => {
                self.mode = Idle;
                acts.push(Stop(StopKind::Initial));
            }
            (Locked, Up) | (Locked, Timer) => {}
            (Steering, Up) => {
                self.mode = Idle;
                acts.push(Stop(StopKind::Steer));
            }
            (Steering, Down) | (Steering, Timer) => {}
            (Answering, Up) => {
                self.mode = Idle;
                acts.push(Stop(StopKind::Answer));
            }
            (Answering, Down) | (Answering, Timer) => {}
        }
        acts
    }
}

fn normalize(text: &str) -> String {
    text.to_ascii_lowercase()
        .replace([',', '.', '!', '?', ';', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// "stop", "cancel", "never mind": cancel the running task by voice.
pub fn is_cancel_phrase(text: &str) -> bool {
    matches!(
        normalize(text).as_str(),
        "stop"
            | "stop it"
            | "cancel"
            | "cancel that"
            | "cancel it"
            | "never mind"
            | "nevermind"
            | "never mind that"
            | "forget it"
    )
}

/// Spoken approval answer. `None` means it was not an answer; the utterance is
/// then treated as a steering message.
pub fn parse_decision(text: &str) -> Option<bool> {
    const YES: &[&str] = &[
        "yes",
        "yeah",
        "yep",
        "yup",
        "sure",
        "ok",
        "okay",
        "go ahead",
        "do it",
        "send it",
        "approve",
        "approved",
        "confirm",
        "confirmed",
    ];
    const NO: &[&str] = &[
        "no", "nope", "nah", "don't", "do not", "deny", "reject", "stop", "cancel", "wait",
    ];
    let normalized = normalize(text);
    if YES.contains(&normalized.as_str()) {
        return Some(true);
    }
    if NO.contains(&normalized.as_str()) {
        return Some(false);
    }
    let first = normalized.split_whitespace().next()?;
    if YES.contains(&first) {
        return Some(true);
    }
    if NO.contains(&first) {
        return Some(false);
    }
    None
}

pub struct SessionDeps {
    pub voice: Arc<dyn VoiceEngine>,
    pub overlay: Arc<dyn Overlay>,
    pub model: Arc<RwLock<Option<Arc<dyn ModelClient>>>>,
    pub tools: Arc<ToolRegistry>,
    pub gate: Arc<dyn SafetyGate>,
    pub settings: Arc<RwLock<Settings>>,
    pub artifacts: Arc<Mutex<DevArtifacts>>,
    pub history: Arc<HistoryStore>,
}

struct TaskMeta {
    transcript: String,
    target_window: String,
    model_id: String,
    started_at: Instant,
}

struct Task {
    steer: mpsc::UnboundedSender<SteerMsg>,
    cancel: CancellationToken,
    meta: TaskMeta,
    _join: tokio::task::JoinHandle<()>,
}

struct Session {
    deps: SessionDeps,
    machine: Machine,
    recording: bool,
    locked: bool,
    partial: String,
    press_context: Option<WindowContext>,
    task: Option<Task>,
    pending_approval: Option<oneshot::Sender<bool>>,
    pending_events_rx: Option<mpsc::UnboundedReceiver<RunEvent>>,
    voice_updates_tx: mpsc::UnboundedSender<VoiceUpdate>,
}

/// Run the session until the hotkey channel closes or Ctrl+C.
pub async fn run(
    deps: SessionDeps,
    mut hotkeys: mpsc::UnboundedReceiver<HotkeyEvent>,
    mut commands: Option<mpsc::UnboundedReceiver<SessionCommand>>,
) -> Result<()> {
    let (voice_tx, mut voice_rx) = mpsc::unbounded_channel::<VoiceUpdate>();
    let mut session = Session {
        deps,
        machine: Machine::new(),
        recording: false,
        locked: false,
        partial: String::new(),
        press_context: None,
        task: None,
        pending_approval: None,
        pending_events_rx: None,
        voice_updates_tx: voice_tx,
    };
    let (tx, mut task_events_rx) = mpsc::unbounded_channel::<RunEvent>();
    let _keepalive = tx;

    loop {
        let deadline = session.machine.deadline;
        let sleep_until = tokio::time::sleep_until(tokio::time::Instant::from_std(
            deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(3600)),
        ));

        tokio::select! {
            ev = hotkeys.recv() => match ev {
                Some(ev) => session.on_hotkey(ev).await,
                None => break,
            },
            upd = voice_rx.recv() => {
                if let Some(upd) = upd {
                    session.on_voice_update(upd);
                }
            }
            ev = task_events_rx.recv() => {
                if let Some(ev) = ev {
                    session.on_run_event(ev);
                }
            }
            cmd = async {
                match commands.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(cmd) = cmd {
                    session.on_command(cmd).await;
                }
            }
            _ = sleep_until, if deadline.is_some() => {
                session.on_event(Ev::Timer).await;
            }
            _ = tokio::signal::ctrl_c() => {
                session.shutdown().await;
                break;
            }
        }

        if let Some(rx) = session.pending_events_rx.take() {
            task_events_rx = rx;
        }
    }

    session.shutdown().await;
    Ok(())
}

impl Session {
    async fn on_command(&mut self, cmd: SessionCommand) {
        match cmd {
            SessionCommand::Cancel => self.on_event(Ev::Kill).await,
            SessionCommand::Approve(yes) => {
                if let Some(respond) = self.pending_approval.take() {
                    let _ = respond.send(yes);
                }
            }
            SessionCommand::SimulateUtterance(text) => {
                let ctx = self.capture_context();
                self.spawn_task(text, Some(ctx));
            }
        }
    }

    fn on_voice_update(&mut self, upd: VoiceUpdate) {
        if !self.recording {
            return;
        }
        match upd {
            VoiceUpdate::Level(level) => {
                self.deps.overlay.set_level(level);
            }
            VoiceUpdate::Partial(text) => {
                self.partial = text.clone();
                self.deps.overlay.set(PillState::Listening {
                    locked: self.locked,
                    partial: text,
                });
            }
        }
    }

    async fn on_hotkey(&mut self, ev: HotkeyEvent) {
        match ev {
            HotkeyEvent::Down => self.on_event(Ev::Down).await,
            HotkeyEvent::Up => self.on_event(Ev::Up).await,
            HotkeyEvent::Kill => self.on_event(Ev::Kill).await,
        }
    }

    async fn on_event(&mut self, ev: Ev) {
        let acts = self.machine.on(
            ev,
            Instant::now(),
            self.task.is_some(),
            self.pending_approval.is_some(),
        );
        for act in acts {
            self.exec(act).await;
        }
    }

    fn capture_context(&self) -> WindowContext {
        let excluded = self.deps.settings.read().unwrap().excluded_apps.clone();
        context::capture_filtered(&excluded)
    }

    async fn exec(&mut self, act: Act) {
        match act {
            Act::Start => {
                if self.recording {
                    return;
                }
                self.locked = false;
                self.partial.clear();
                match self.deps.voice.start(self.voice_updates_tx.clone()).await {
                    Ok(()) => {
                        self.recording = true;
                        if self.machine.mode == Mode::Listening {
                            self.press_context = Some(self.capture_context());
                        }
                        self.deps.overlay.set(PillState::Listening {
                            locked: false,
                            partial: String::new(),
                        });
                    }
                    Err(e) => {
                        self.deps.overlay.set(PillState::Error {
                            message: e.message,
                        });
                    }
                }
            }
            Act::LockNow => {
                self.locked = true;
                self.deps.overlay.set(PillState::Listening {
                    locked: true,
                    partial: self.partial.clone(),
                });
            }
            Act::CancelAll => {
                if self.recording {
                    let _ = self.deps.voice.cancel().await;
                    self.recording = false;
                }
                self.locked = false;
                self.partial.clear();
                if let Some(respond) = self.pending_approval.take() {
                    let _ = respond.send(false);
                }
                if let Some(task) = &self.task {
                    task.cancel.cancel();
                }
                self.press_context = None;
                self.deps.overlay.set(PillState::Idle);
            }
            Act::Stop(kind) => {
                if !self.recording {
                    return;
                }
                self.recording = false;
                self.locked = false;
                self.deps.overlay.set_level(0.0);
                match self.deps.voice.stop().await {
                    Err(e) => {
                        self.deps.overlay.set(PillState::Error {
                            message: e.message,
                        });
                    }
                    Ok(StopOutcome::NoSpeech) => {
                        self.deps.overlay.set(PillState::Idle);
                    }
                    Ok(StopOutcome::Transcript(text)) => {
                        self.route_transcript(kind, text).await;
                    }
                }
            }
        }
    }

    async fn route_transcript(&mut self, kind: StopKind, text: String) {
        match kind {
            StopKind::Initial => {
                let ctx = self.press_context.take();
                self.spawn_task(text, ctx);
            }
            StopKind::Steer => {
                if is_cancel_phrase(&text) {
                    if let Some(task) = &self.task {
                        task.cancel.cancel();
                    }
                    return;
                }
                match &self.task {
                    Some(task) => {
                        let _ = task.steer.send(SteerMsg::Steer(text));
                    }
                    None => self.spawn_task(text, None),
                }
            }
            StopKind::Answer => {
                if let Some(respond) = self.pending_approval.take() {
                    match parse_decision(&text) {
                        Some(approved) => {
                            let _ = respond.send(approved);
                        }
                        None => {
                            self.pending_approval = Some(respond);
                            if let Some(task) = &self.task {
                                let _ = task.steer.send(SteerMsg::Steer(text));
                            }
                        }
                    }
                } else if let Some(task) = &self.task {
                    let _ = task.steer.send(SteerMsg::Steer(text));
                } else {
                    self.spawn_task(text, None);
                }
            }
        }
    }

    fn spawn_task(&mut self, transcript: String, ctx: Option<WindowContext>) {
        let Some(model) = self.deps.model.read().unwrap().clone() else {
            self.deps.overlay.set(PillState::Error {
                message: "No model signed in — open Settings → Model".to_string(),
            });
            return;
        };
        let ctx = ctx.unwrap_or_else(|| self.capture_context());
        let run_config: RunConfig = self.deps.settings.read().unwrap().limits.to_run_config();
        // Reset shared artifact buffer for the new task.
        *self.deps.artifacts.lock().unwrap() = DevArtifacts::default();

        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let (events_tx, events_rx) = mpsc::unbounded_channel();

        let meta = TaskMeta {
            transcript: transcript.clone(),
            target_window: ctx.summary(),
            model_id: model.model_id().to_string(),
            started_at: Instant::now(),
        };

        let run = AgentRun::new(
            model,
            self.deps.tools.clone(),
            self.deps.gate.clone(),
            self.deps.overlay.clone(),
            run_config,
            transcript,
            ctx,
            RunChannels {
                steer: steer_rx,
                events: events_tx,
                cancel: cancel.clone(),
            },
        )
        .with_artifacts(self.deps.artifacts.clone());

        self.task = Some(Task {
            steer: steer_tx,
            cancel,
            meta,
            _join: tokio::spawn(async move {
                let _ = run.run().await;
            }),
        });
        self.pending_events_rx = Some(events_rx);
    }

    fn on_run_event(&mut self, ev: RunEvent) {
        match ev {
            RunEvent::NeedsApproval { action, respond } => {
                self.pending_approval = Some(respond);
                self.deps.overlay.set(PillState::NeedsApproval { action });
            }
            RunEvent::Finished(outcome) => {
                if let Some(task) = self.task.take() {
                    let (steps, artifacts) = match &outcome {
                        RunOutcome::Done {
                            steps, artifacts, ..
                        } => (steps.clone(), artifacts.clone()),
                        _ => (Vec::new(), self.deps.artifacts.lock().unwrap().clone()),
                    };
                    let summary = outcome.summary_text();
                    // Copy dev artifacts (or summary) to clipboard automatically on completion.
                    if matches!(outcome, RunOutcome::Done { .. }) {
                        let md = if artifacts.is_empty() {
                            summary.clone()
                        } else {
                            artifacts.to_markdown(&task.meta.transcript, &summary)
                        };
                        let _ = clipboard::copy_text(&md);
                    }
                    let entry = HistoryEntry {
                        id: HistoryEntry::new_id(),
                        timestamp_unix_ms: now_unix_ms(),
                        transcript: task.meta.transcript,
                        target_window: task.meta.target_window,
                        model: task.meta.model_id,
                        status: outcome.status_label().to_string(),
                        summary,
                        duration_ms: task.meta.started_at.elapsed().as_millis() as u64,
                        steps,
                        artifacts,
                    };
                    let _ = self.deps.history.append(&entry);
                }
                self.pending_approval = None;
            }
        }
    }

    async fn shutdown(&mut self) {
        if self.recording {
            let _ = self.deps.voice.cancel().await;
            self.recording = false;
        }
        if let Some(task) = &self.task {
            task.cancel.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_evs(machine: &mut Machine, evs: &[(Ev, bool, bool)]) -> Vec<Act> {
        let mut acts = Vec::new();
        for (ev, task, approval) in evs {
            acts.extend(machine.on(*ev, Instant::now(), *task, *approval));
        }
        acts
    }

    #[test]
    fn hold_and_release_sends_one_utterance() {
        let mut m = Machine::new();
        let acts = run_evs(&mut m, &[(Ev::Down, false, false), (Ev::Up, false, false)]);
        assert_eq!(acts, vec![Act::Start]);
        assert_eq!(m.mode, Mode::TapPending);
        let acts = run_evs(&mut m, &[(Ev::Timer, false, false)]);
        assert_eq!(acts, vec![Act::Stop(StopKind::Initial)]);
        assert_eq!(m.mode, Mode::Idle);
    }

    #[test]
    fn double_tap_locks_and_next_press_sends() {
        let mut m = Machine::new();
        run_evs(&mut m, &[(Ev::Down, false, false), (Ev::Up, false, false)]);
        let acts = run_evs(&mut m, &[(Ev::Down, false, false)]);
        assert_eq!(acts, vec![Act::LockNow]);
        assert_eq!(m.mode, Mode::Locked);
        assert!(run_evs(&mut m, &[(Ev::Up, false, false)]).is_empty());
        let acts = run_evs(&mut m, &[(Ev::Down, false, false)]);
        assert_eq!(acts, vec![Act::Stop(StopKind::Initial)]);
        assert_eq!(m.mode, Mode::Idle);
    }

    #[test]
    fn press_while_running_steers() {
        let mut m = Machine::new();
        let acts = run_evs(&mut m, &[(Ev::Down, true, false)]);
        assert_eq!(acts, vec![Act::Start]);
        assert_eq!(m.mode, Mode::Steering);
        let acts = run_evs(&mut m, &[(Ev::Up, true, false)]);
        assert_eq!(acts, vec![Act::Stop(StopKind::Steer)]);
    }

    #[test]
    fn approval_takes_precedence_over_steering() {
        let mut m = Machine::new();
        let acts = run_evs(&mut m, &[(Ev::Down, true, true)]);
        assert_eq!(acts, vec![Act::Start]);
        assert_eq!(m.mode, Mode::Answering);
        let acts = run_evs(&mut m, &[(Ev::Up, true, true)]);
        assert_eq!(acts, vec![Act::Stop(StopKind::Answer)]);
    }

    #[test]
    fn kill_cancels_from_any_mode() {
        let mut m = Machine::new();
        run_evs(&mut m, &[(Ev::Down, false, false)]);
        let acts = run_evs(&mut m, &[(Ev::Kill, true, false)]);
        assert_eq!(acts, vec![Act::CancelAll]);
        assert_eq!(m.mode, Mode::Idle);
        assert!(m.deadline.is_none());

        let mut m = Machine::new();
        assert!(run_evs(&mut m, &[(Ev::Kill, false, false)]).is_empty());
    }

    #[test]
    fn decision_phrases() {
        assert_eq!(parse_decision("Yes."), Some(true));
        assert_eq!(parse_decision("no, wait"), Some(false));
        assert_eq!(parse_decision("go ahead"), Some(true));
        assert_eq!(parse_decision("not yet, scroll down first"), None);
        assert!(is_cancel_phrase("Never mind"));
        assert!(!is_cancel_phrase("stop the server and restart it"));
    }
}
