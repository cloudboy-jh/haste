use super::*;
use crate::dictation;
use crate::timing::{self, Metric};
use futures_util::future::BoxFuture;
use std::future::{pending, Future};
use tokio::task::JoinHandle;

pub(super) enum Probe<T> {
    Idle,
    Changed,
    Checking(JoinHandle<Result<Option<T>>>),
}

pub(super) struct Origin<T = dictation::Target> {
    pub(super) window: Option<WindowContext>,
    pub(super) field: Probe<T>,
}

pub(super) enum Spoken<T = dictation::Target> {
    Request(String, Option<WindowContext>),
    Insert(Arc<str>, T),
}

impl<T> Origin<T> {
    async fn probe(self) -> Result<Option<T>, Failure> {
        let probe = match self.field {
            Probe::Idle => return Ok(None),
            Probe::Changed => {
                return Err(Failure::Field(Error::new(
                    "The active app changed. Speak again.",
                )))
            }
            Probe::Checking(probe) => probe,
        };
        tokio::time::timeout(Duration::from_secs(5), probe)
            .await
            .map_err(|_| {
                Failure::Field(Error::new("The app took too long to check the text box."))
            })?
            .map_err(|_| Failure::Field(Error::new("Could not check the text box.")))?
            .map_err(Failure::Field)
    }

    async fn target(self) -> Result<T, Failure> {
        self.probe()
            .await?
            .ok_or_else(|| Failure::Field(no_field()))
    }

    // Only explicit requests and armed task replies may bypass a slow editor.
    // A failed check is never evidence that speech was meant for the agent.
    pub(super) async fn resolve(mut self, outcome: StopOutcome, reply: bool) -> CaptureResult<T> {
        let StopOutcome::Transcript(text) = outcome else {
            return Ok(None);
        };
        if text.trim().is_empty() {
            return Ok(None);
        }
        let address = addressed(&text);
        if let Some(body) = after_word(address.unwrap_or(&text), "dictate") {
            let body = dictation_text(body)?;
            return Ok(Some(Spoken::Insert(body, self.target().await?)));
        }
        let window = self.window.take();
        if reply || address.is_some() {
            // Conversation parsing strips the address for new requests.
            let request = match (reply, address) {
                (true, Some(body)) => body.to_owned(),
                _ => text,
            };
            return Ok(Some(Spoken::Request(request, window)));
        }
        Ok(Some(match self.probe().await? {
            Some(target) => Spoken::Insert(text.into(), target),
            None => Spoken::Request(text, window),
        }))
    }
}

fn no_field() -> Error {
    Error::new("Click in a text box before dictating.")
}

fn probe_field(
    window: context::Press,
    focus: impl Fn() -> Result<Option<context::Press>>,
    capture: impl FnOnce() -> Result<Option<dictation::Target>>,
) -> Result<Option<dictation::Target>> {
    use context::Focus;
    let changed =
        || Error::new("The text box changed. Click where you want to dictate and try again.");
    let press = focus()?.ok_or_else(changed)?;
    let expected = context::Press {
        focus: press.focus,
        ..window
    };
    if press != expected {
        return Err(changed());
    }
    match press.focus {
        Focus::Idle => return Ok(None),
        Focus::Control(0) | Focus::Caret(0) => return Err(changed()),
        _ => {}
    }
    let target = capture()?;
    if focus()? != Some(press)
        || target
            .as_ref()
            .is_some_and(|field| !field.matches_press(press))
        || (target.is_none() && matches!(press.focus, Focus::Caret(_)))
    {
        return Err(changed());
    }
    Ok(target)
}

// An allowed foreground change permits a command but invalidates the
// original context. Never borrow a title or field from the new window.
fn authorize_origin<T>(
    press: Option<context::Press>,
    current: impl FnOnce() -> Result<Option<context::Press>>,
    authorize: impl Fn(Option<context::Press>) -> Result<T>,
) -> Result<Option<T>, Failure> {
    let authorized = authorize(press).map_err(Failure::Access)?;
    let current = current().map_err(Failure::Access)?;
    if current != press {
        authorize(current).map_err(Failure::Access)?;
        return Ok(None);
    }
    Ok(Some(authorized))
}

// Check the original app and start the editor probe alongside recording.
fn origin(
    settings: Arc<RwLock<Settings>>,
    need_window: bool,
    activity: Option<mpsc::Sender<()>>,
) -> impl Future<Output = Result<Origin, Failure>> + Send + 'static {
    let press = context::command_press();
    let pointer_display = if need_window {
        #[cfg(windows)]
        let display = crate::platform::workspace::display_for(std::ptr::null_mut(), true);
        #[cfg(target_os = "macos")]
        let display = crate::platform::workspace::pointer_display();
        #[cfg(not(any(windows, target_os = "macos")))]
        let display = None;
        display
    } else {
        None
    };
    let excluded = settings.read().unwrap().excluded_apps.clone();
    async move {
        let press = press.map_err(Failure::Access)?;
        if press.is_none() {
            tokio::time::sleep(context::HANDOFF).await;
        }
        tokio::task::spawn_blocking(move || {
            let authorized = authorize_origin(press, context::command_press, |app| {
                context::authorize(app, &excluded)
            })?;
            let field = if authorized.is_none() {
                // A handoff loses the original destination. Addressed commands
                // can still run without it, but ordinary speech cannot.
                Probe::Changed
            } else if let Some(window) =
                press.filter(|p| p.window_id != 0 && p.pid != std::process::id())
            {
                // A discarded gesture can outlive its caller in a UIA provider.
                Probe::Checking(tokio::task::spawn_blocking(move || {
                    let _activity = activity;
                    #[cfg(target_os = "macos")]
                    let focus = || context::voice_press(window);
                    #[cfg(not(target_os = "macos"))]
                    let focus = context::voice_press;
                    probe_field(window, focus, || {
                        // Release the lock before waiting for the editor.
                        let snapshot = settings.read().unwrap().clone();
                        dictation::capture(&snapshot)
                    })
                }))
            } else {
                Probe::Idle
            };
            let window = need_window.then(|| {
                let mut window =
                    authorized.map_or_else(WindowContext::unknown, context::Authorized::context);
                window.pointer_display = pointer_display;
                window
            });
            Ok(Origin { window, field })
        })
        .await
        .map_err(|_| Failure::Access(Error::new("Could not check the active app.")))?
    }
}

type CaptureResult<T = dictation::Target> = Result<Option<Spoken<T>>, Failure>;

struct Capture {
    reply: Option<tasks::Reply>,
    machine: Machine,
    partial: String,
    started_at: Instant,
    warm: bool,
    provisional_until: Option<Instant>,
    sent_at: Option<Instant>,
    submit: Option<oneshot::Sender<Instant>>,
    updates: mpsc::UnboundedReceiver<VoiceUpdate>,
    result: BoxFuture<'static, CaptureResult>,
    provisional_failure: Option<Failure>,
}

impl Capture {
    fn listening(&self) -> PillState {
        PillState::Listening {
            locked: self.machine.tap_to_talk || self.machine.mode == Mode::Locked,
            partial: self.partial.clone(),
        }
    }
}

pub(super) enum Input {
    Update(VoiceUpdate),
    Final(CaptureResult),
    ConfirmedFailure,
    Released(Result<()>),
    Delivered(Result<(), Failure>),
    DeliveryCancelled,
}

struct Delivery {
    cancel: CancellationToken,
    job: JoinHandle<Result<(), Failure>>,
}

struct Speech {
    sent_at: Instant,
    duration_ms: u64,
    warm: bool,
}

enum Edit {
    Dictate(Arc<str>),
    Paste(Arc<str>),
}

fn dictation_text(body: &str) -> Result<Arc<str>, Failure> {
    if body.is_empty() {
        return Err(Failure::Field(Error::new(
            "Say “Dictate” followed by the text to insert.",
        )));
    }
    Ok(body.into())
}

/// Each capture owns its update channel, so buffered words cannot leak into
/// the following gesture. Start, inference and polish never block the actor.
#[derive(Default)]
pub(super) struct Mic {
    capture: Option<Capture>,
    cleanup: Option<BoxFuture<'static, Result<()>>>,
    delivery: Option<Delivery>,
}

impl Mic {
    pub(super) fn busy(&self) -> bool {
        self.owns_pill() || self.cleanup.is_some()
    }

    pub(super) fn owns_pill(&self) -> bool {
        self.capture.is_some() || self.delivery.is_some()
    }

    pub(super) fn listening(&self) -> bool {
        self.capture.as_ref().is_some_and(|capture| {
            capture.submit.is_some()
                && capture.provisional_until.is_none()
                && capture.provisional_failure.is_none()
        })
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        let capture = self.capture.as_ref()?;
        capture.provisional_until.or(capture.machine.deadline)
    }

    pub(super) async fn next(&mut self) -> Input {
        if let Some(cleanup) = self.cleanup.as_mut() {
            return Input::Released(cleanup.await);
        }
        if let Some(Delivery { job, cancel }) = self.delivery.as_mut() {
            return Input::Delivered(match job.await {
                _ if cancel.is_cancelled() => return Input::DeliveryCancelled,
                Ok(result) => result,
                Err(e) if e.is_cancelled() => return Input::DeliveryCancelled,
                Err(_) => Err(Failure::Delivery(Error::new(
                    "Dictation stopped. Check the text before trying again.",
                ))),
            });
        }
        let Some(capture) = &mut self.capture else {
            return pending().await;
        };
        if capture.provisional_failure.is_some() {
            if capture.provisional_until.is_some() {
                return pending().await;
            }
            return Input::ConfirmedFailure;
        }
        tokio::select! {
            biased;
            result = &mut capture.result => Input::Final(result),
            Some(update) = capture.updates.recv(), if capture.submit.is_some() => Input::Update(update),
        }
    }

    fn begin(
        &mut self,
        event: Ev,
        tap_to_talk: bool,
        deps: &SessionDeps,
        reply: Option<tasks::Reply>,
        activity: Option<mpsc::Sender<()>>,
    ) {
        let started_at = Instant::now();
        let mut machine = Machine::new();
        machine.tap_to_talk = tap_to_talk;
        let destination = origin(deps.settings.clone(), reply.is_none(), activity);
        machine.on(
            event,
            started_at,
            reply.is_some(),
            reply.is_some_and(|r| r.answering),
        );
        let voice = deps.voice.clone();
        let warm = voice.is_warm();
        let (tx, updates) = mpsc::unbounded_channel();
        let (submit, release) = oneshot::channel::<Instant>();
        let result = Box::pin(async move {
            // Both clocks start at the press, not when the other branch
            // finishes. In particular, never charge speech time to routing.
            let routing = async {
                let result = destination.await;
                timing::record_voice(Metric::CommandRouting, started_at.elapsed(), warm);
                result
            };
            let audio = async {
                voice.start(tx).await.map_err(Failure::Activation)?;
                timing::record_voice(Metric::Activation, started_at.elapsed(), warm);
                let sent_at = release
                    .await
                    .map_err(|_| Failure::Activation(Error::new("Voice gesture ended")))?;
                let result = voice.stop().await.map_err(Failure::Recognition)?;
                if matches!(&result, StopOutcome::Transcript(text) if !text.trim().is_empty()) {
                    timing::record_voice(Metric::Recognition, sent_at.elapsed(), warm);
                }
                Ok(result)
            };
            let (origin, outcome) = tokio::try_join!(routing, audio)?;
            origin.resolve(outcome, reply.is_some()).await
        });
        let capture = Capture {
            reply,
            machine,
            partial: String::new(),
            started_at,
            warm,
            // Solo modifier presses can still turn into e.g. Alt+Tab. Wait
            // for a clean release or a sustained hold before cueing the mic.
            provisional_until: (event == Ev::SoloDown)
                .then(|| started_at + Duration::from_millis(120)),
            sent_at: None,
            submit: Some(submit),
            updates,
            result,
            provisional_failure: None,
        };
        timing::listening_started(started_at, warm);
        deps.overlay.set(capture.listening());
        self.capture = Some(capture);
    }

    pub(super) fn stop_from_pill(&mut self, deps: &SessionDeps) {
        // A late click must never submit a fresh hold-to-talk gesture.
        if self.capture.as_ref().is_some_and(|c| {
            c.submit.is_some() && (c.machine.tap_to_talk || c.machine.mode == Mode::Locked)
        }) {
            self.edge(Ev::Down, deps);
        }
    }

    fn edge(&mut self, event: Ev, deps: &SessionDeps) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        let now = Instant::now();
        if matches!(event, Ev::Up | Ev::Timer) {
            capture.provisional_until = None;
        }
        if capture.provisional_failure.is_some() {
            if event == Ev::Discard {
                self.capture = None;
            }
            return;
        }
        let actions = capture.machine.on(event, now, false, false);
        if capture.machine.mode == Mode::TapPending && event == Ev::Up {
            capture.sent_at = Some(now);
        }
        for action in actions {
            match action {
                Act::LockNow => {
                    capture.sent_at = None;
                    deps.overlay.set(capture.listening());
                }
                Act::Stop(_) => {
                    let sent_at = *capture.sent_at.get_or_insert(now);
                    if let Some(submit) = capture.submit.take() {
                        let _ = submit.send(sent_at);
                    }
                    capture.updates.close();
                    deps.overlay.set_level(Default::default());
                    deps.overlay.set(PillState::Thinking);
                }
                Act::DiscardRecording => {
                    self.discard(deps);
                    return;
                }
                Act::Start | Act::CancelAll => unreachable!(),
            }
        }
    }

    fn discard(&mut self, deps: &SessionDeps) {
        if let Some(capture) = self.capture.take() {
            deps.overlay.set_level(Default::default());
            if capture.provisional_failure.is_none() {
                self.release(deps);
            }
        }
    }

    fn release(&mut self, deps: &SessionDeps) {
        if self.cleanup.is_none() {
            let voice = deps.voice.clone();
            self.cleanup = Some(Box::pin(async move { voice.cancel().await }));
        }
    }

    pub(super) fn cancel(&mut self, deps: &SessionDeps) {
        self.discard(deps);
        if let Some(delivery) = &self.delivery {
            // Keep the restart barrier until any in-progress synchronous
            // mutation returns and releases its reservation.
            delivery.cancel.cancel();
        }
    }

    fn deliver(
        &mut self,
        deps: &SessionDeps,
        destination: impl Future<Output = Result<dictation::Target, Failure>> + Send + 'static,
        edit: Edit,
        speech: Option<Speech>,
    ) {
        let settings = deps.settings.read().unwrap().clone();
        let overlay = deps.overlay.clone();
        let dictations = deps.dictations.clone();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let job = tokio::spawn(async move {
            let target = tokio::select! {
                biased;
                _ = token.cancelled() => return Ok(()),
                target = destination => target?,
            };
            let (text, dictated) = match edit {
                Edit::Dictate(text) => (
                    dictation::remember(text).map_err(Failure::Recognition)?,
                    true,
                ),
                Edit::Paste(text) => (text, false),
            };
            let app = context::process_name_for_pid(target.pid()).unwrap_or_default();
            let result = target.insert(&text, &settings, token.clone()).await;
            let mut changed = false;
            // Keep words that didn't land too, so they can be copied. Paste
            // Last repeats an earlier entry, and a cancelled one isn't wanted.
            if dictated && !token.is_cancelled() {
                let entry = DictationEntry {
                    id: HistoryEntry::new_id(),
                    timestamp_unix_ms: now_unix_ms(),
                    text: result.as_deref().unwrap_or(&text).trim().to_owned(),
                    app,
                    duration_ms: speech.as_ref().map_or(0, |speech| speech.duration_ms),
                    inserted: result.is_ok(),
                };
                match dictations.append(&entry) {
                    Ok(()) => changed = true,
                    Err(_) => eprintln!("Haste: could not save dictation history"),
                }
            }
            if let (Some(speech), Ok(inserted)) = (&speech, &result) {
                timing::record_voice(Metric::Insertion, speech.sent_at.elapsed(), speech.warm);
                changed |= settings.statistics
                    && crate::storage::events::dictation(
                        inserted.split_whitespace().count(),
                        speech.duration_ms,
                    );
            }
            if changed {
                overlay.history_changed();
            }
            result.map(drop).map_err(|e| {
                Failure::Delivery(if speech.is_some() {
                    dictation::retry(e, &settings)
                } else {
                    e
                })
            })
        });
        self.delivery = Some(Delivery { cancel, job });
    }
}

impl Session {
    // Unlike a modifier chord, losing the listener or pausing ends even a
    // locked recording. Once submitted, recognition and delivery continue.
    pub(super) fn discard_unsubmitted(&mut self) {
        if self
            .mic
            .capture
            .as_ref()
            .is_some_and(|c| c.submit.is_some())
        {
            self.mic.discard(&self.deps);
            self.project(None);
        }
    }

    pub(super) fn start_from_pill(&mut self, activity: Option<mpsc::Sender<()>>) {
        if self.voice_paused || self.mic.busy() || !self.tasks.is_empty() || self.answers.busy() {
            return;
        }
        self.stop_preview();
        self.mic.begin(Ev::Down, true, &self.deps, None, activity);
    }

    pub(super) fn dictate_now(&mut self, body: &str) {
        self.edit_now(dictation_text(body).map(Edit::Dictate), None);
    }

    fn edit_now(&mut self, edit: Result<Edit, Failure>, activity: Option<mpsc::Sender<()>>) {
        if self.mic.owns_pill() {
            return;
        }
        let edit = match edit {
            Ok(edit) => edit,
            Err(error) => return self.error(error),
        };
        let destination = origin(self.deps.settings.clone(), false, activity);
        self.deps.overlay.set(PillState::Thinking);
        self.mic.deliver(
            &self.deps,
            async move { destination.await?.target().await },
            edit,
            None,
        );
    }

    pub(super) fn hotkey(&mut self, hotkey: HotkeyEvent, activity: Option<mpsc::Sender<()>>) {
        let edge = match hotkey {
            HotkeyEvent::Kill => return self.kill(),
            #[cfg(target_os = "macos")]
            HotkeyEvent::Unavailable => return self.discard_unsubmitted(),
            _ if self.voice_paused => return,
            HotkeyEvent::PasteLast => {
                self.interrupt_answer();
                let edit = dictation::last()
                    .map(Edit::Paste)
                    .ok_or(Failure::NothingToPaste);
                return self.edit_now(edit, activity);
            }
            HotkeyEvent::Down(Talk::Agent) => Ev::Down,
            HotkeyEvent::SoloDown(Talk::Agent) => Ev::SoloDown,
            HotkeyEvent::Discard(Talk::Agent) => Ev::Discard,
            HotkeyEvent::Up(Talk::Agent) => Ev::Up,
        };
        if let Some(capture) = &self.mic.capture {
            if capture.submit.is_some() {
                self.mic.edge(edge, &self.deps);
                if !self.mic.owns_pill() {
                    self.project(None);
                }
            }
        } else if self.mic.delivery.is_none() && matches!(edge, Ev::Down | Ev::SoloDown) {
            self.interrupt_answer();
            let reply = self.tasks.take_reply();
            let tap = self.deps.settings.read().unwrap().tap_to_talk;
            self.mic.begin(edge, tap, &self.deps, reply, activity);
            if reply.is_some() {
                self.refresh(None);
            }
        }
    }

    pub(super) fn timer(&mut self) {
        self.mic.edge(Ev::Timer, &self.deps);
    }

    pub(super) fn input(&mut self, event: Input) {
        match event {
            Input::Update(VoiceUpdate::Level(level)) => self.deps.overlay.set_level(level),
            Input::Update(VoiceUpdate::Partial(text)) => {
                let capture = self.mic.capture.as_mut().unwrap();
                if text.trim().is_empty() || capture.partial == text {
                    return;
                }
                if capture.partial.is_empty() {
                    timing::record_voice(
                        Metric::FirstWord,
                        capture.started_at.elapsed(),
                        capture.warm,
                    );
                }
                capture.partial = text;
                self.deps.overlay.set(capture.listening());
            }
            Input::Released(result) => {
                self.mic.cleanup = None;
                if let Err(e) = result {
                    eprintln!("Haste: microphone cleanup failed: {}", e.message);
                }
            }
            Input::DeliveryCancelled => {
                self.mic.delivery = None;
                self.project(None);
            }
            Input::Delivered(result) => {
                self.mic.delivery = None;
                match result {
                    Ok(()) => self.project(Some(PillState::Done {
                        summary: "Inserted".into(),
                        artifacts: Default::default(),
                    })),
                    Err(e) => self.error(e),
                }
            }
            Input::ConfirmedFailure => {
                let capture = self.mic.capture.take().unwrap();
                self.error(capture.provisional_failure.unwrap());
            }
            Input::Final(result) => {
                let mut capture = self.mic.capture.take().unwrap();
                self.deps.overlay.set_level(Default::default());
                let spoken = match result {
                    Ok(Some(spoken)) => spoken,
                    Ok(None) => return self.project(None),
                    Err(error @ Failure::Field(_)) => return self.error(error),
                    Err(error) => {
                        self.mic.release(&self.deps);
                        // A fast privacy denial can beat the Tab in Alt+Tab.
                        // Stop audio immediately, but wait for a real gesture
                        // before displaying an error.
                        if capture.provisional_until.is_some() {
                            capture.provisional_failure = Some(error);
                            self.mic.capture = Some(capture);
                            return;
                        }
                        return self.error(error);
                    }
                };
                let sent_at = capture.sent_at.unwrap_or_else(Instant::now);
                match spoken {
                    Spoken::Insert(text, target) => {
                        let speech = Speech {
                            sent_at,
                            duration_ms: sent_at
                                .saturating_duration_since(capture.started_at)
                                .as_millis() as u64,
                            warm: capture.warm,
                        };
                        self.mic.deliver(
                            &self.deps,
                            std::future::ready(Ok(target)),
                            Edit::Dictate(text),
                            Some(speech),
                        );
                    }
                    Spoken::Request(text, window) => {
                        if let Some(reply) = capture.reply {
                            self.direct(reply, text);
                        } else {
                            self.start(text, window.unwrap(), sent_at, Some(capture.warm));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use context::{Focus, Press, Surface};

    const WINDOW: Press = Press {
        window_id: 41,
        pid: 7,
        thread: 9,
        surface: Surface::App,
        focus: Focus::Idle,
    };

    #[test]
    fn foreground_changes_require_both_apps_to_be_allowed_and_lose_context() {
        let allowed = Some(WINDOW);
        let blocked = Some(Press { pid: 8, ..WINDOW });
        let authorize = |app| {
            if app == blocked {
                Err(Error::new("excluded"))
            } else {
                Ok("title")
            }
        };
        for (press, current) in [(allowed, blocked), (blocked, allowed), (None, blocked)] {
            assert!(matches!(
                authorize_origin(press, || Ok(current), authorize),
                Err(Failure::Access(_))
            ));
        }
        for (press, current) in [(allowed, None), (None, allowed)] {
            assert_eq!(
                authorize_origin(press, || Ok(current), authorize).unwrap(),
                None
            );
        }
    }

    #[test]
    fn missing_focus_and_window_handoffs_never_probe_a_later_editor() {
        let window = WINDOW;
        let editor = Press {
            focus: Focus::Control(42),
            ..window
        };
        for current in [
            None,
            Some(Press {
                focus: Focus::Control(0),
                ..window
            }),
            Some(Press {
                focus: Focus::Caret(0),
                ..window
            }),
            Some(Press {
                window_id: 99,
                ..editor
            }),
            Some(Press { pid: 8, ..editor }),
        ] {
            assert!(probe_field(
                window,
                || Ok(current),
                || panic!("must not read a different editor"),
            )
            .is_err());
        }
        let result = probe_field(
            window,
            || Ok(Some(editor)),
            || Err(Error::new("protected editor")),
        );
        assert!(matches!(result, Err(e) if e.message == "protected editor"));
    }

    #[test]
    fn only_a_stable_non_editor_or_idle_focus_allows_ordinary_requests() {
        let control = Press {
            focus: Focus::Control(42),
            ..WINDOW
        };
        let caret = Press {
            focus: Focus::Caret(42),
            ..WINDOW
        };
        assert!(matches!(
            probe_field(WINDOW, || Ok(Some(WINDOW)), || panic!()),
            Ok(None)
        ));
        assert!(matches!(
            probe_field(WINDOW, || Ok(Some(control)), || Ok(None)),
            Ok(None)
        ));
        assert!(probe_field(WINDOW, || Ok(Some(caret)), || Ok(None)).is_err());
        let current = std::cell::Cell::new(control);
        assert!(probe_field(
            WINDOW,
            || Ok(Some(current.get())),
            || {
                current.set(caret);
                Ok(None)
            }
        )
        .is_err());
    }

    #[tokio::test]
    async fn the_same_words_insert_in_an_editor_and_run_elsewhere() {
        let origin = |target: Option<u64>| Origin {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(async move { Ok(target) })),
        };
        for phrase in [
            "Dictation test.",
            "Hello!",
            "What is a mutex?",
            "Open Spotify",
            "Send that",
            "Hastening",
            "Haste.",
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(origin(Some(42)).resolve(speech.clone(), false).await,
                Ok(Some(Spoken::Insert(text, 42))) if &*text == phrase)
            );
            assert!(matches!(origin(None).resolve(speech, false).await,
                Ok(Some(Spoken::Request(text, Some(_)))) if text == phrase));
        }
        let command = StopOutcome::Transcript("Haste, open Spotify".into());
        assert!(matches!(origin(Some(42)).resolve(command, false).await,
            Ok(Some(Spoken::Request(text, _))) if conversation::classify(&text, false).1 == "open Spotify"));
        let lost: Origin<u64> = Origin {
            window: Some(WindowContext::unknown()),
            field: Probe::Changed,
        };
        assert!(matches!(
            lost.resolve(StopOutcome::Transcript("Send that".into()), false)
                .await,
            Err(Failure::Field(_))
        ));
        for (phrase, expected) in [
            ("Dictate Haste, open Spotify", "Haste, open Spotify"),
            ("Haste, dictate yes", "yes"),
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(origin(Some(42)).resolve(speech.clone(), true).await,
                Ok(Some(Spoken::Insert(text, 42))) if &*text == expected)
            );
            assert!(matches!(
                origin(None).resolve(speech, false).await,
                Err(Failure::Field(_))
            ));
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    #[ignore = "times the current authorized foreground; no microphone or dispatch"]
    async fn command_route_latency() {
        let settings = Arc::new(RwLock::new(Settings::load()));
        let mut samples = [Duration::ZERO; 21];
        for elapsed in &mut samples {
            let start = Instant::now();
            let route = origin(settings.clone(), true, None).await.unwrap();
            *elapsed = start.elapsed();
            assert!(route.window.is_some());
        }
        let (first, warm) = samples.split_first_mut().unwrap();
        warm.sort_unstable();
        eprintln!(
            "Command routing: first {first:?}, median {:?}, p95 {:?} (n={})",
            (warm[9] + warm[10]) / 2,
            warm[18],
            warm.len()
        );
    }
}
