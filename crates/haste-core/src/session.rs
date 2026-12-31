//! The session: hotkey press → embedded Parakeet STT → live pill shimmer +
//! streaming words → transcript routing, plus steering / approvals / kill and
//! automatic History, including interrupted tasks.

mod answers;
#[cfg(target_os = "macos")]
pub(crate) mod chat;
mod conversation;
mod mic;
mod mic_test;
#[cfg(target_os = "macos")]
mod remote_task;
#[cfg(target_os = "macos")]
pub(crate) use answers::{PhoneConversation, PhoneIntent};
#[cfg(target_os = "macos")]
pub use remote_task::RemoteTask;
#[cfg(target_os = "macos")]
pub(crate) use remote_task::DECLINED;
mod replay;
pub use replay::replay;
mod tasks;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use tasks::live;

use crate::agent::model::ModelClient;
use crate::agent::run::{AgentRun, RunChannels, RunEvent, RunOutcome, SteerMsg};
use crate::agent::tools::ToolRegistry;
use crate::context::{self, WindowContext};
use crate::error::{Error, Result};
use crate::hotkey::{HotkeyEvent, Talk};
use crate::overlay::{Overlay, PillState};
use crate::safety::SafetyGate;
use crate::sound::Cue;
use crate::storage::{
    now_unix_ms, DevArtifacts, DictationEntry, DictationStore, HistoryEntry, HistoryStore, Settings,
};
use crate::trace::{Request, Source, Status, Verification};
use crate::voice::{MicrophoneMode, StopOutcome, VoiceEngine, VoiceUpdate};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Grace after key-up before a tap is sent; a second press inside it locks
/// recording on (double-tap).
pub const GRACE_MS: u64 = crate::hotkey::DOUBLE_TAP_MS;

fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let text = text.trim();
    if !text.get(..word.len())?.eq_ignore_ascii_case(word) {
        return None;
    }
    let rest = &text[word.len()..];
    let separator = |c: char| c.is_whitespace() || ",.:;!?".contains(c);
    (rest.is_empty() || rest.starts_with(separator)).then(|| rest.trim_start_matches(separator))
}

fn addressed(text: &str) -> Option<&str> {
    after_word(text, "haste").filter(|body| !body.is_empty())
}

/// Reserve explicit dictation before any conversation or command parsing.
/// An empty payload must never reach a provider.
pub(crate) fn dictated(text: &str) -> Option<&str> {
    after_word(addressed(text).unwrap_or(text), "dictate")
}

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
    SoloDown,
    Discard,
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
    DiscardRecording,
    CancelAll,
}

/// Optional UI commands from the pinned pill / tray (Stop, Approve, Deny,
/// Simulate press for dev testing).
#[derive(Debug)]
pub enum SessionCommand {
    Cancel,
    StartListening {
        source: Source,
    },
    DismissError,
    StopListening,
    /// Transcribe for review only. Never route these words as a local request.
    #[cfg(target_os = "macos")]
    MachineSpeech {
        result: oneshot::Sender<Result<String, String>>,
    },
    /// Inhibit local voice shortcuts independently of the user's pause setting.
    #[cfg(target_os = "macos")]
    MachineTarget(bool),
    /// Suspend global voice shortcuts for this session, not submitted work.
    PauseVoice(bool),
    TestMicrophone(MicrophoneMode, oneshot::Sender<Result<f32>>),
    StopMicrophoneTest,
    /// Preview only. A live decision must identify the displayed approval.
    Approve(bool),
    Select(u64),
    Pause(u64, bool),
    StopTask(u64),
    Decide(u64, bool),
    Choose(u64, usize),
    SteerTask(u64),
    /// A reviewed desktop draft, never parsed as a spoken approval or stop.
    #[cfg(target_os = "macos")]
    FollowUp {
        id: u64,
        text: String,
    },
    /// Home always starts a new task, never an armed reply or a dictation.
    #[cfg(target_os = "macos")]
    Dispatch(String),
    #[cfg(target_os = "macos")]
    RecordTask(Source),
    /// An explicit Discover selection starts new work, never a steering reply.
    Example(Source, &'static str),
    #[cfg(target_os = "macos")]
    Remote(RemoteTask),
    SimulateUtterance(String),
}

pub struct SessionControls {
    pub commands: mpsc::UnboundedReceiver<SessionCommand>,
    /// A live dev runner restarts when the last active operation drops its
    /// sender. Production and headless sessions have no restart barrier.
    pub dev_activity: Option<mpsc::WeakSender<()>>,
}

/// Pure press machine. A steering or answering gesture is explicitly armed
/// for one task. Unrelated work cannot change the meaning of an active press.
#[derive(Debug)]
pub struct Machine {
    pub mode: Mode,
    pub deadline: Option<Instant>,
    tap_to_talk: bool,
    deferred_solo: bool,
    pressed_at: Option<Instant>,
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
            tap_to_talk: false,
            deferred_solo: false,
            pressed_at: None,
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
        // A modifier can become a chord at any time. Only commit a second
        // press (lock or submit) on clean release. In those modes the normal
        // Up following Down is a no-op.
        let ev = if ev == Up && std::mem::take(&mut self.deferred_solo) {
            Down
        } else {
            ev
        };
        match (self.mode, ev) {
            (_, Kill) => {
                self.deferred_solo = false;
                self.deadline = None;
                if self.mode != Idle || task_running || approval_pending {
                    acts.push(CancelAll);
                }
                self.mode = Idle;
            }
            (_, Discard) => {
                let deferred = std::mem::take(&mut self.deferred_solo);
                if !deferred || self.mode == TapPending {
                    self.deadline = None;
                    self.mode = Idle;
                    acts.push(DiscardRecording);
                }
            }
            (Idle, Down | SoloDown) => {
                self.pressed_at = Some(now);
                self.mode = if approval_pending {
                    Answering
                } else if task_running {
                    Steering
                } else {
                    Listening
                };
                acts.push(Start);
            }
            (_, SoloDown) => {
                self.deadline = None;
                self.deferred_solo = true;
            }
            (Idle, Up) | (Idle, Timer) => {}
            (Listening | Steering | Answering, Up) if self.tap_to_talk => {}
            (Listening | Steering | Answering, Down) if self.tap_to_talk => {
                let kind = match self.mode {
                    Steering => StopKind::Steer,
                    Answering => StopKind::Answer,
                    _ => StopKind::Initial,
                };
                self.mode = Idle;
                acts.push(Stop(kind));
            }
            (Listening, Down) => {}
            (Listening, Up)
                if self.pressed_at.is_some_and(|pressed| {
                    now.duration_since(pressed) >= Duration::from_millis(GRACE_MS)
                }) =>
            {
                // A real hold cannot be the first half of a double-tap.
                self.mode = Idle;
                acts.push(Stop(StopKind::Initial));
            }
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
                acts.push(Stop(StopKind::Initial));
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
    let words = normalize(text);
    let words = words.strip_prefix("please ").unwrap_or(&words);
    matches!(
        words.strip_suffix(" please").unwrap_or(words),
        "stop"
            | "stop it"
            | "stop that"
            | "stop this task"
            | "stop the task"
            | "cancel"
            | "cancel this task"
            | "cancel the task"
            | "scratch that"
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
        "accept",
        "approve",
        "approved",
        "confirm",
        "confirmed",
    ];
    const NO: &[&str] = &[
        "no", "nope", "nah", "don't", "don’t", "deny", "decline", "reject", "stop", "cancel",
        "wait",
    ];
    let normalized = normalize(text);
    if YES.contains(&normalized.as_str())
        || normalized
            .strip_suffix(" please")
            .is_some_and(|answer| YES.contains(&answer))
    {
        return Some(true);
    }
    let first = normalized.split_whitespace().next()?;
    if NO.contains(&first) || normalized.starts_with("do not ") || normalized == "do not" {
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
    pub dictations: Arc<DictationStore>,
}

impl SessionDeps {
    fn append_history(&self, entry: &HistoryEntry) -> Result<()> {
        self.history.append(entry)?;
        self.overlay.history_changed();
        Ok(())
    }
}

// Voice problems appear in the pill and never in the task history.
// Only the fixed summaries may be logged. Provider errors (including their
// fixes) can contain device names, paths, or details about an editor.
#[derive(Debug)]
enum Failure {
    Activation(Error),
    Recognition(Error),
    Access(Error),
    Field(Error),
    Delivery(Error),
    NothingToPaste,
    TaskLimit,
    ReplyChanged,
}

impl Failure {
    fn status(&self) -> Status {
        match self {
            Self::Activation(_) => Status::Microphone,
            Self::Recognition(_) => Status::Recognition,
            Self::Access(_) => Status::Access,
            Self::Field(_) => Status::Field,
            Self::Delivery(_) | Self::NothingToPaste => Status::Failed,
            Self::TaskLimit => Status::Busy,
            Self::ReplyChanged => Status::Stale,
        }
    }

    fn delivery_summary(error: &Error) -> &'static str {
        #[cfg(target_os = "macos")]
        if error.message == crate::clipboard::UNREAD {
            return "The app didn't request the text. Check the text box before trying again.";
        }
        match crate::control::code(&error.message) {
            "no_effect" => "The editor reported no change. Check the text box before pasting.",
            "unverified" => "The editor changed. Check the words and cursor before pasting again.",
            "uncertain" => "Couldn't verify the edit. Check the text box before trying again.",
            _ => "Couldn't insert text. Check the text box and try again.",
        }
    }

    fn summary(&self) -> &'static str {
        match self {
            Self::Activation(_) => {
                "Activation failed. Check your microphone and voice model in Settings."
            }
            Self::Recognition(_) => "Transcription failed. Check your microphone and speak again.",
            Self::Access(_) => {
                "Routing failed. Unlock your desktop and try again in an allowed app."
            }
            Self::Field(_) => "Click in a writable text box and speak again.",
            Self::Delivery(e) => Self::delivery_summary(e),
            Self::NothingToPaste => "Nothing to paste. Dictate some text first.",
            Self::TaskLimit => "Task limit reached. Finish or stop a task first.",
            Self::ReplyChanged => {
                "The task or approval changed. Select the task again to give directions."
            }
        }
    }

    fn message(self) -> String {
        let mut error = match self {
            Self::Activation(e) | Self::Recognition(e) if e.fix.is_some() => e,
            Self::Access(mut e) => {
                e.fix
                    .get_or_insert_with(|| "Try again in an allowed app.".into());
                e
            }
            Self::Delivery(mut e)
                if matches!(
                    crate::control::code(&e.message),
                    "uncertain" | "unverified" | "no_effect"
                ) =>
            {
                e.message = Self::delivery_summary(&e).into();
                e
            }
            Self::Field(e) | Self::Delivery(e) => e,
            _ => return self.summary().into(),
        };
        if let Some(fix) = error.fix {
            error.message.push('\n');
            error.message.push_str(&fix);
        }
        error.message
    }
}

/// One actor owns all control decisions, including UI projection. Audio,
/// focused-field detection and independent runs return through separate
/// channels; none of them can consume another task's approval or transcript.
struct Session {
    deps: SessionDeps,
    mic: mic::Mic,
    voice_paused: bool,
    #[cfg(target_os = "macos")]
    machine_target: bool,
    preview: Option<mic_test::MicTest>,
    tasks: tasks::Tasks,
    answers: answers::Answers,
    updates: mpsc::UnboundedSender<tasks::Update>,
    notice: Option<Instant>,
}

/// Run until both desktop input channels close or Ctrl+C.
pub async fn run(
    deps: SessionDeps,
    mut hotkeys: mpsc::UnboundedReceiver<HotkeyEvent>,
    controls: Option<SessionControls>,
) -> Result<()> {
    let (mut commands, dev_activity) = match controls {
        Some(controls) => (Some(controls.commands), controls.dev_activity),
        None => (None, None),
    };
    let acquire = |activity: &mut Option<mpsc::Sender<()>>| {
        let Some(dev) = &dev_activity else {
            return true;
        };
        if activity.is_none() {
            *activity = dev.upgrade();
        }
        activity.is_some()
    };
    let mut activity = None;
    let mut hotkeys_open = true;
    crate::timing::enable(deps.settings.read().unwrap().statistics);
    let (updates, mut activity_rx) = mpsc::unbounded_channel();
    let mut session = Session {
        deps,
        mic: mic::Mic::default(),
        voice_paused: false,
        #[cfg(target_os = "macos")]
        machine_target: false,
        preview: None,
        tasks: tasks::Tasks::default(),
        answers: answers::Answers::default(),
        updates,
        notice: None,
    };

    // Build the local catalog once without holding up hotkey registration or audio.
    tokio::task::spawn_blocking(crate::actions::launch::count);
    loop {
        let listening = session.mic.listening();
        #[cfg(windows)]
        let held = session.mic.command_held();
        let deadline = session.mic.deadline().or(session.notice);
        tokio::select! {
            // Queued releases, kill and a second tap precede the tap timer.
            biased;
            ev = hotkeys.recv(), if hotkeys_open => match ev {
                #[cfg(target_os = "macos")]
                Some(HotkeyEvent::Unavailable) => session.hotkey(HotkeyEvent::Unavailable, None),
                Some(ev) => {
                    if !acquire(&mut activity) { break; }
                    session.stop_preview();
                    session.hotkey(ev, activity.clone());
                }
                None if commands.is_none() => break,
                None => {
                    hotkeys_open = false;
                    session.discard_unsubmitted();
                }
            },
            cmd = async {
                match commands.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(cmd) = cmd {
                    if !acquire(&mut activity) { break; }
                    match cmd {
                        #[cfg(target_os = "macos")]
                        SessionCommand::RecordTask(source) => session.record_task(source, activity.clone()),
                        SessionCommand::StartListening { source } => {
                            session.start_from_surface(source, activity.clone())
                        }
                        other => session.command(other),
                    }
                } else if !hotkeys_open {
                    break;
                } else {
                    commands = None;
                    session.stop_preview();
                }
            }
            level = async { session.preview.as_mut().unwrap().levels.recv().await }, if session.preview.is_some() => {
                match level {
                    Some(level) => session.deps.overlay.set_level(level),
                    None => session.stop_preview(),
                }
            }
            _ = async {
                if let Some(deadline) = deadline {
                    tokio::time::sleep_until(deadline.into()).await;
                } else {
                    std::future::pending().await
                }
            } => {
                if session.mic.deadline().is_some() {
                    session.timer();
                } else {
                    session.notice = None;
                    session.project(None);
                }
            }
            event = session.mic.next() => {
                if matches!(event, mic::Input::Delivered(Ok(()))) {
                    session.cue(Cue::Inserted);
                }
                session.input(event);
            }
            answer = session.answers.next() => {
                let state = session.answers.finish(answer, &session.deps);
                session.respond(state);
            }
            (run, event) = session.tasks.next(&session.deps) => {
                if !session.mic.owns_pill() {
                    let cue = match &event {
                        RunEvent::NeedsApproval { .. }
                        | RunEvent::Choice { .. }
                        | RunEvent::ReviewPlan { .. }
                        | RunEvent::Finished { outcome: RunOutcome::Question { .. }, .. } => Cue::Approval,
                        RunEvent::Finished { outcome: RunOutcome::Done { .. }, .. } => Cue::Complete,
                        RunEvent::Finished { outcome: RunOutcome::Cancelled, .. } => Cue::Cancelled,
                        RunEvent::Finished { .. } => Cue::Error,
                    };
                    session.cue(cue);
                }
                let terminal = session.tasks.event(run, event, &session.deps);
                session.refresh(terminal);
            }
            Some(update) = activity_rx.recv() => {
                let foreground = !session.mic.owns_pill() && session.notice.is_none();
                if session.tasks.update(update, session.deps.overlay.as_ref(), foreground) {
                    session.refresh(None);
                }
            }
            _ = tokio::signal::ctrl_c() => break,
        }
        if session.mic.owns_pill() {
            session.notice = None;
        }
        crate::hotkey::set_listening(session.mic.recording());
        #[cfg(windows)]
        if held != session.mic.command_held() {
            session.deps.overlay.command_held(!held);
        }
        match (listening, session.mic.listening()) {
            (false, true) => session.cue(Cue::Listen),
            (true, false) if session.mic.owns_pill() => session.cue(Cue::Release),
            (true, false) if session.notice.is_none() => session.cue(Cue::Cancelled),
            _ => {}
        }
        // Keep the same lease through mic startup, tap grace, final
        // transcription, approval, tool cleanup and the history write. The
        // pill may already show Idle while cancellation is still draining.
        if session.preview.is_none()
            && !session.mic.busy()
            && session.tasks.is_empty()
            && !session.answers.busy()
        {
            activity = None;
        }
    }

    crate::hotkey::set_listening(false);
    #[cfg(windows)]
    if session.mic.command_held() {
        session.deps.overlay.command_held(false);
    }
    session.shutdown().await;
    Ok(())
}

impl Session {
    fn cue(&self, cue: Cue) {
        if !cfg!(test) {
            crate::sound::play(cue, &self.deps.settings.read().unwrap());
        }
    }

    fn stop_preview(&mut self) {
        if self.preview.take().is_some() {
            self.deps.overlay.set_level(Default::default());
            self.project(None);
        }
    }

    fn command(&mut self, command: SessionCommand) {
        match command {
            SessionCommand::TestMicrophone(mode, done) => mic_test::start(self, mode, done),
            SessionCommand::StopMicrophoneTest => self.stop_preview(),
            SessionCommand::StopListening => self.mic.stop_from_pill(&self.deps),
            SessionCommand::DismissError => {
                if self.notice.take().is_some() {
                    self.project(None);
                }
            }
            #[cfg(target_os = "macos")]
            SessionCommand::MachineSpeech { result } => self.machine_speech(result),
            #[cfg(target_os = "macos")]
            SessionCommand::MachineTarget(selected) => {
                if self.machine_target != selected {
                    self.machine_target = selected;
                    self.mic.discard(&self.deps);
                    self.project(None);
                }
            }
            #[cfg(target_os = "macos")]
            SessionCommand::Cancel if self.mic.machine_speech() => {
                self.mic.discard(&self.deps);
                self.project(None);
            }
            #[cfg(target_os = "macos")]
            SessionCommand::Remote(request) => {
                if self
                    .tasks
                    .remote(&self.deps, &self.updates, request, context::capture_allowed)
                {
                    self.stop_preview();
                    if !self.mic.owns_pill() {
                        self.cue(Cue::Approval);
                    }
                    self.refresh(None);
                }
            }
            SessionCommand::PauseVoice(paused) => {
                self.voice_paused = paused;
                if paused {
                    self.stop_preview();
                    self.discard_unsubmitted();
                }
            }
            other => {
                self.preview = None;
                self.control(other);
            }
        }
    }

    fn control(&mut self, command: SessionCommand) {
        use crate::trace::{Activation, Input};
        match command {
            SessionCommand::Cancel => self.kill(),
            #[cfg(target_os = "macos")]
            SessionCommand::Dispatch(text) => {
                if text.trim().is_empty() {
                    return;
                }
                if self.mic.busy() || self.answers.busy() {
                    self.respond(PillState::Reply {
                        text: "Finish your current request, then send this task again.".into(),
                    });
                    return;
                }
                if dictated(&text).is_some() {
                    self.respond(PillState::Reply {
                        text: "Use the dictation shortcut to type those words.".into(),
                    });
                    return;
                }
                let origin =
                    context::capture_allowed(&self.deps.settings.read().unwrap().excluded_apps);
                match origin {
                    Ok(context) => {
                        let now = Instant::now();
                        let request = Request::new(now, Source::Home)
                            .with_input(Activation::Submit, Input::Text);
                        self.start(text, context, now, Some(request));
                    }
                    Err(error) => self.error(Failure::Access(error)),
                }
            }
            SessionCommand::Example(source, phrase) => {
                if self.mic.busy() || self.answers.busy() {
                    return;
                }
                let now = Instant::now();
                let request =
                    Request::new(now, source).with_input(Activation::Click, Input::Preset);
                if let Some(body) = dictated(phrase) {
                    return self.dictate_now(body, request);
                }
                let origin =
                    context::capture_allowed(&self.deps.settings.read().unwrap().excluded_apps);
                match origin {
                    Ok(context) => self.start(phrase.into(), context, now, Some(request)),
                    Err(error) => {
                        request.finish(Status::Access, Verification::NotRun);
                        self.error(Failure::Access(error));
                    }
                }
            }
            #[cfg(target_os = "macos")]
            SessionCommand::FollowUp { id, text } => {
                let request = Request::follow_up(Source::Companion);
                let result = self.tasks.follow_up(id, text);
                self.finish_reply(request, result);
            }
            SessionCommand::SimulateUtterance(text) => {
                if text.trim().is_empty() {
                    return;
                }
                self.interrupt_answer();
                if let Some(body) = dictated(&text) {
                    return self.dictate_now(body, Request::new(Instant::now(), Source::Desktop));
                }
                if let Some(reply) = self.tasks.take_reply() {
                    let mut request = Request::new(Instant::now(), Source::Desktop);
                    request.route(crate::trace::Route::Reply);
                    self.direct(reply, text, request);
                } else {
                    let context = context::capture_filtered(
                        &self.deps.settings.read().unwrap().excluded_apps,
                    );
                    self.start(text, context, Instant::now(), None);
                }
            }
            command => {
                self.interrupt_answer();
                self.tasks.command(command);
                self.refresh(None);
            }
        }
    }

    fn start(
        &mut self,
        text: String,
        context: WindowContext,
        sent_at: Instant,
        request: Option<Request>,
    ) {
        let request = request.unwrap_or_else(|| Request::new(sent_at, Source::Desktop));
        let Some((text, request)) = self.route_speech(text, request) else {
            return;
        };
        match self.tasks.start(
            &self.deps,
            self.updates.clone(),
            text,
            context,
            sent_at,
            request,
        ) {
            Ok(()) => {
                self.cue(Cue::Accepted);
                self.refresh(None);
            }
            Err(error) => self.error(error),
        }
    }

    fn direct(&mut self, reply: tasks::Reply, text: String, request: Request) {
        let result = self.tasks.direct(reply, text);
        self.finish_reply(request, result);
    }

    fn finish_reply(&mut self, request: Request, result: std::result::Result<(), Failure>) {
        match result {
            Ok(()) => {
                request.finish(Status::Completed, Verification::NotApplicable);
                self.refresh(None);
            }
            Err(error) => {
                request.finish(error.status(), Verification::NotRun);
                self.error(error);
            }
        }
    }

    fn refresh(&self, terminal: Option<PillState>) {
        let views = self.tasks.views();
        #[cfg(any(windows, target_os = "macos"))]
        self.tasks.publish(&views, &self.updates);
        self.deps.overlay.tasks(views);
        self.project(terminal);
    }

    fn project(&self, terminal: Option<PillState>) {
        if self.mic.owns_pill() || self.notice.is_some() {
            return;
        }
        let selected = self.tasks.pill(&self.deps.settings.read().unwrap());
        self.deps
            .overlay
            .set(selected.or(terminal).unwrap_or(PillState::Idle));
    }

    fn error(&mut self, failure: Failure) {
        if std::env::var_os("HASTE_DEV_RUNNER").is_some() {
            eprintln!("Haste: {}", failure.summary());
        }
        if !self.mic.owns_pill() {
            self.cue(Cue::Error);
            let seconds = if matches!(failure, Failure::Field(_) | Failure::Delivery(_)) {
                8
            } else {
                5
            };
            self.notice = Some(Instant::now() + Duration::from_secs(seconds));
            self.deps.overlay.set(PillState::Error {
                message: failure.message(),
            });
        }
    }

    fn kill(&mut self) {
        self.answers = answers::Answers::default();
        self.tasks.cancel_all();
        self.mic.cancel(&self.deps);
        self.notice = None;
        self.refresh(None);
    }

    async fn shutdown(&mut self) {
        self.preview = None;
        self.kill();
        while self.mic.busy() || !self.tasks.is_empty() {
            tokio::select! {
                event = self.mic.next() => self.input(event),
                (run, event) = self.tasks.next(&self.deps) => {
                    let terminal = self.tasks.event(run, event, &self.deps);
                    self.refresh(terminal);
                }
            }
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
    fn long_hold_sends_on_release_without_capturing_a_second_tap_window() {
        let mut machine = Machine::new();
        let press = Instant::now();
        machine.on(Ev::SoloDown, press, false, false);
        assert_eq!(
            machine.on(Ev::Up, press + Duration::from_secs(1), false, false),
            [Act::Stop(StopKind::Initial)]
        );
        assert_eq!(machine.mode, Mode::Idle);
        assert!(machine.deadline.is_none());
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
    fn alt_chord_discards_audio_without_cancelling_the_task_or_answering() {
        for (task, approval) in [(false, false), (true, false), (true, true)] {
            let mut m = Machine::new();
            let acts = run_evs(
                &mut m,
                &[
                    (Ev::SoloDown, task, approval),
                    (Ev::Discard, task, approval),
                ],
            );
            assert_eq!(acts, [Act::Start, Act::DiscardRecording]);
            assert_eq!(m.mode, Mode::Idle);
            assert!(m.deadline.is_none());
        }
    }

    #[test]
    fn chord_inside_double_tap_window_never_locks_or_sends() {
        let mut m = Machine::new();
        run_evs(
            &mut m,
            &[(Ev::SoloDown, false, false), (Ev::Up, false, false)],
        );
        assert!(m.on(Ev::SoloDown, Instant::now(), false, false).is_empty());
        assert!(m.deadline.is_none());
        assert_eq!(
            m.on(Ev::Discard, Instant::now(), false, false),
            [Act::DiscardRecording]
        );
        assert_eq!(m.mode, Mode::Idle);
    }

    #[test]
    fn chord_leaves_hands_free_recording_until_next_clean_alt_release() {
        for tap_to_talk in [false, true] {
            let mut m = Machine {
                tap_to_talk,
                ..Machine::new()
            };
            let press = [(Ev::SoloDown, false, false), (Ev::Up, false, false)];
            assert_eq!(run_evs(&mut m, &press), [Act::Start]);
            if !tap_to_talk {
                assert_eq!(run_evs(&mut m, &press), [Act::LockNow]);
            }
            let before = m.mode;
            assert!(run_evs(
                &mut m,
                &[(Ev::SoloDown, false, false), (Ev::Discard, false, false)]
            )
            .is_empty());
            assert_eq!(m.mode, before);
            assert!(m.on(Ev::SoloDown, Instant::now(), false, false).is_empty());
            assert_eq!(
                m.on(Ev::Up, Instant::now(), false, false),
                [Act::Stop(StopKind::Initial)]
            );
        }
    }

    #[test]
    fn tap_ignores_release_and_stops_on_next_press_with_original_route() {
        for (task, approval, kind) in [
            (false, false, StopKind::Initial),
            (true, false, StopKind::Steer),
            (true, true, StopKind::Answer),
        ] {
            let mut m = Machine {
                tap_to_talk: true,
                ..Machine::new()
            };
            let acts = run_evs(
                &mut m,
                &[(Ev::Down, task, approval), (Ev::Up, task, approval)],
            );
            assert_eq!(acts, vec![Act::Start]);
            assert!(m.deadline.is_none());
            let acts = run_evs(&mut m, &[(Ev::Down, false, false), (Ev::Up, false, false)]);
            assert_eq!(acts, vec![Act::Stop(kind)]);
            assert_eq!(m.mode, Mode::Idle);
        }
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
        assert_eq!(
            run_evs(&mut m, &[(Ev::Kill, true, false)]),
            vec![Act::CancelAll]
        );
    }

    #[test]
    fn decision_phrases() {
        assert_eq!(parse_decision("Yes."), Some(true));
        assert_eq!(parse_decision("yes, please"), Some(true));
        assert_eq!(parse_decision("yes but don't publish"), None);
        assert_eq!(parse_decision("no, wait"), Some(false));
        assert_eq!(parse_decision("go ahead"), Some(true));
        assert_eq!(parse_decision("not yet, scroll down first"), None);
        assert!(is_cancel_phrase("Never mind"));
        assert!(is_cancel_phrase("Please stop this task."));
        assert!(is_cancel_phrase("Scratch that, please."));
        assert!(!is_cancel_phrase("Scratch that, check the archive instead"));
        assert_eq!(parse_decision("Don’t send that"), Some(false));
        assert_eq!(parse_decision("Do not approve this"), Some(false));
        assert!(!is_cancel_phrase("stop the server and restart it"));
    }
}
