use super::*;
use crate::dictation;
use crate::storage::ListeningStyle;
use crate::timing::{self, Metric};
use crate::trace::{self, Activation, Intent, Route as TraceRoute};
use futures_util::future::BoxFuture;
use std::future::{pending, Future};
use std::sync::OnceLock;
use tokio::task::JoinHandle;

pub(super) enum Probe<T> {
    Idle,
    Changed,
    #[cfg(target_os = "macos")]
    NoAccessibility,
    Checking(JoinHandle<Result<Option<T>>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    Auto,
    WakeWord,
    Command,
    Task,
    Reply,
}

pub(super) struct Origin<T = dictation::Target> {
    pub(super) window: Option<WindowContext>,
    pub(super) field: Probe<T>,
}

pub(super) enum Spoken<T = dictation::Target> {
    Request(String, Option<WindowContext>),
    Insert(Arc<str>, T),
    /// Words with nowhere to go. Keep them so they can be copied.
    Unplaced {
        text: Arc<str>,
        app: String,
        failure: Failure,
    },
}

const APP_CHANGED: &str = "The active app changed. Speak again.";
const NO_FIELD: &str = "Click in a text box before dictating.";

// Never keep words aimed at a protected field or an app that refused access.
fn unplaced(failure: &Failure) -> bool {
    matches!(failure, Failure::Field(e)
        if [context::NO_TEXT_BOX, context::UNCERTAIN_EDITOR, APP_CHANGED, NO_FIELD]
            .contains(&e.message.as_str()))
}

impl<T> Origin<T> {
    async fn probe(self) -> Result<Option<T>, Failure> {
        let probe = match self.field {
            Probe::Idle => return Ok(None),
            Probe::Changed => return Err(Failure::Field(Error::new(APP_CHANGED))),
            #[cfg(target_os = "macos")]
            Probe::NoAccessibility => {
                return Err(Failure::Field(Error::new(
                    "Allow Accessibility for dictation or use the Command button.",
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
    pub(super) async fn resolve(mut self, outcome: StopOutcome, route: Route) -> CaptureResult<T> {
        let StopOutcome::Transcript(text) = outcome else {
            return Ok(None);
        };
        if text.trim().is_empty() {
            return Ok(None);
        }
        let address = (route != Route::Auto).then(|| addressed(&text)).flatten();
        let window = self.window.take();
        let app = || {
            window
                .as_ref()
                .map_or_else(String::new, |w| w.process_name.clone())
        };
        if route == Route::Task {
            return if dictated(&text).is_some() {
                Err(Failure::Field(Error::new(
                    "Use Talk in a text field to dictate.",
                )))
            } else {
                Ok(Some(Spoken::Request(text, window)))
            };
        }
        if let Some(body) = after_word(address.unwrap_or(&text), "dictate") {
            let text = dictation_text(body)?;
            return match self.target().await {
                Ok(target) => Ok(Some(Spoken::Insert(text, target))),
                Err(failure) if unplaced(&failure) => Ok(Some(Spoken::Unplaced {
                    text,
                    app: app(),
                    failure,
                })),
                Err(failure) => Err(failure),
            };
        }
        if matches!(route, Route::Command | Route::Reply) || address.is_some() {
            // Conversation parsing strips the address for new requests.
            let request = match (route, address) {
                (Route::Reply, Some(body)) => body.to_owned(),
                _ => text,
            };
            return Ok(Some(Spoken::Request(request, window)));
        }
        let field = self.probe().await;
        // A sound-alike isn't an explicit address. Never let it bypass an
        // uncertain editor or a protected field.
        if route == Route::WakeWord && field.is_ok() {
            if let Some(body) = misheard(&text) {
                return Ok(Some(Spoken::Request(body.to_owned(), window)));
            }
        }
        Ok(Some(match field {
            Ok(Some(target)) => Spoken::Insert(text.into(), target),
            // In an editor with the wake word off, “Haste, dictate …” is
            // literal. Outside one, command parsing would strip “Haste”;
            // never let the resulting dictation payload reach a provider.
            Ok(None) if dictated(&text).is_some() => Spoken::Unplaced {
                text: text.into(),
                app: app(),
                failure: Failure::Field(no_field()),
            },
            Ok(None) => Spoken::Request(text, window),
            // A complete local command is safe to run. Anything else might be
            // private text, so it must not reach a model.
            Err(Failure::Field(e))
                if e.message == context::NO_TEXT_BOX && crate::brain::known(&text) =>
            {
                Spoken::Request(text, window)
            }
            Err(failure) if unplaced(&failure) => Spoken::Unplaced {
                text: text.into(),
                app: app(),
                failure,
            },
            Err(failure) => return Err(failure),
        }))
    }
}

fn no_field() -> Error {
    Error::new(NO_FIELD)
}

fn keep(
    dictations: &DictationStore,
    id: &str,
    text: &str,
    app: String,
    duration_ms: u64,
    inserted: bool,
) -> bool {
    let entry = DictationEntry {
        id: id.to_owned(),
        timestamp_unix_ms: now_unix_ms(),
        text: text.trim().to_owned(),
        app,
        duration_ms,
        inserted,
    };
    let saved = dictations.append(&entry).is_ok();
    if !saved {
        eprintln!("Haste: could not save dictation history");
    }
    saved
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
    match press.focus.handle() {
        None => return Ok(None),
        Some(0) => return Err(changed()),
        Some(_) => {}
    }
    let target = capture()?;
    if focus()? != Some(press)
        || match &target {
            Some(field) => !field.matches_press(press),
            None => !matches!(press.focus, Focus::Control(_)),
        }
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

// The editor can resolve before or after the first words. Only the recording
// that started the probe can receive its verdict; the target stays in Origin.
pub(super) enum Preview {
    Waiting(oneshot::Receiver<Preview>),
    Hidden,
    Dictation,
    Command,
}

// Check the original app and start the editor probe alongside recording.
fn origin(
    settings: Arc<RwLock<Settings>>,
    need_window: bool,
    activity: Option<mpsc::Sender<()>>,
    preview: Option<oneshot::Sender<Preview>>,
) -> impl Future<Output = Result<Origin, Failure>> + Send + 'static {
    let press = context::command_press();
    // Only sample coordinates on the press path. Display enumeration can
    // involve several WindowServer round trips and must not delay the mic.
    #[cfg(target_os = "macos")]
    let pointer = need_window
        .then(crate::platform::macos::pointer_cg_point)
        .flatten();
    #[cfg(windows)]
    let pointer_display = need_window
        .then(|| crate::platform::workspace::display_for(std::ptr::null_mut(), true))
        .flatten();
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
            #[cfg(target_os = "macos")]
            if !crate::platform::macos::accessibility_trusted() {
                return Ok(Origin {
                    window: need_window.then(WindowContext::unknown),
                    field: Probe::NoAccessibility,
                });
            }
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
                    let target = probe_field(window, focus, || {
                        // Release the lock before waiting for the editor.
                        let snapshot = settings.read().unwrap().clone();
                        dictation::capture(&snapshot)
                    })?;
                    if let Some(tx) = preview {
                        let _ = tx.send(if target.is_some() {
                            Preview::Dictation
                        } else {
                            Preview::Command
                        });
                    }
                    Ok(target)
                }))
            } else {
                if let Some(tx) = preview {
                    let _ = tx.send(Preview::Command);
                }
                Probe::Idle
            };
            let window = need_window.then(|| {
                let mut window =
                    authorized.map_or_else(WindowContext::unknown, context::Authorized::context);
                #[cfg(target_os = "macos")]
                let pointer_display = pointer.and_then(crate::platform::workspace::pointer_display);
                #[cfg(not(any(windows, target_os = "macos")))]
                let pointer_display = None;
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

enum Destination {
    Local(Source, Option<mpsc::Sender<()>>),
    #[cfg(target_os = "macos")]
    Machine(oneshot::Sender<Result<String, String>>),
}

// Machine audio has no Origin, editor probe or Spoken result. Even a dropped
// reviewer cannot turn a transcript into a local command.
enum CaptureJob {
    Local(BoxFuture<'static, CaptureResult>),
    #[cfg(target_os = "macos")]
    Machine {
        result: oneshot::Sender<Result<String, String>>,
        job: BoxFuture<'static, Result<StopOutcome, Failure>>,
    },
}

#[cfg(target_os = "macos")]
async fn machine_access(settings: Arc<RwLock<Settings>>) -> Result<(), Failure> {
    tokio::task::spawn_blocking(move || {
        use crate::platform::macos::{microphone_status, MicrophoneStatus};
        let excluded = settings.read().unwrap().excluded_apps.clone();
        let press = context::command_press().map_err(Failure::Access)?;
        context::authorize(press, &excluded).map_err(Failure::Access)?;
        if microphone_status() != MicrophoneStatus::Authorized {
            return Err(Failure::Field(Error::new(
                "Allow microphone access in System Settings.",
            )));
        }
        Ok(())
    })
    .await
    .map_err(|_| Failure::Access(Error::new("Could not check microphone access.")))?
}

// The capture future and the UI receiver run independently. Keep timestamps
// with this gesture, including when the release wins the race with mic startup.
#[derive(Default)]
struct CaptureTiming {
    audio: Arc<crate::voice::CaptureMarks>,
    ready: OnceLock<Instant>,
    final_text: OnceLock<Instant>,
}

struct Capture {
    reply: Option<tasks::Reply>,
    request: Request,
    marks: Arc<CaptureTiming>,
    machine: Machine,
    partial: String,
    preview: Preview,
    live_words: bool,
    started_at: Instant,
    warm: bool,
    provisional_until: Option<Instant>,
    sent_at: Option<Instant>,
    route: Route,
    solo_held: bool,
    submit: Option<oneshot::Sender<(Instant, Route)>>,
    updates: mpsc::UnboundedReceiver<VoiceUpdate>,
    job: CaptureJob,
    provisional_failure: Option<Failure>,
}

impl Capture {
    fn into_request(mut self) -> Request {
        let request = &mut self.request;
        request.trace.mode = match self.route {
            Route::Auto => trace::Mode::Auto,
            Route::WakeWord => trace::Mode::WakeWord,
            Route::Command | Route::Task => trace::Mode::Command,
            Route::Reply => trace::Mode::Reply,
        };
        request.trace.warm = Some(self.warm);
        request.trace.timing.mic_ready_ms = self.marks.ready.get().map(|t| request.offset(*t));
        request.trace.timing.first_audio_ms = self
            .marks
            .audio
            .first_audio
            .get()
            .map(|t| request.offset(*t));
        request.trace.timing.speech_detected_ms =
            self.marks.audio.speech.get().map(|t| request.offset(*t));
        request.trace.timing.released_ms = self.sent_at.map(|t| request.offset(t));
        request.trace.timing.final_text_ms =
            self.marks.final_text.get().map(|t| request.offset(*t));
        self.request
    }

    fn listening(&self) -> PillState {
        let mut command = matches!(self.preview, Preview::Command);
        let mut words = "";
        if matches!(self.preview, Preview::Dictation) {
            let text = self.partial.trim();
            let address = (self.route == Route::WakeWord)
                .then(|| after_word(text, "haste"))
                .flatten();
            if let Some(body) = after_word(address.unwrap_or(text), "dictate") {
                words = body;
            } else if address.is_some()
                || (self.route == Route::WakeWord && misheard(text).is_some())
            {
                command = true;
            } else {
                words = text;
            }
        }
        PillState::Listening {
            locked: self.machine.tap_to_talk || self.machine.mode == Mode::Locked,
            command,
            partial: if self.live_words {
                words.to_owned()
            } else {
                String::new()
            },
        }
    }
}

pub(super) enum Input {
    Update(VoiceUpdate),
    Preview(Preview),
    Final(CaptureResult),
    #[cfg(target_os = "macos")]
    MachineFinal(Result<StopOutcome, Failure>),
    ConfirmedFailure,
    Released(Result<()>),
    Delivered(Result<(), Failure>),
    DeliveryCancelled,
}

struct Delivery {
    cancel: CancellationToken,
    job: JoinHandle<Result<(), Failure>>,
}

#[derive(Clone, Copy)]
struct Speech {
    sent_at: Instant,
    duration_ms: u64,
    warm: bool,
}

enum Edit {
    Dictate(Arc<str>),
    Paste(dictation::Words),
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

    pub(super) fn recording(&self) -> bool {
        self.capture.as_ref().is_some_and(|c| c.submit.is_some())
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
            result = async {
                match &mut capture.job {
                    CaptureJob::Local(job) => Input::Final(job.await),
                    #[cfg(target_os = "macos")]
                    CaptureJob::Machine { result, job } => tokio::select! {
                        biased;
                        _ = result.closed() => Input::MachineFinal(Err(Failure::Activation(Error::new("Review closed.")))),
                        outcome = job => Input::MachineFinal(outcome),
                    },
                }
            } => result,
            preview = async {
                match &mut capture.preview {
                    Preview::Waiting(rx) => rx.await.unwrap_or(Preview::Hidden),
                    _ => pending().await,
                }
            }, if capture.submit.is_some() => Input::Preview(preview),
            Some(update) = capture.updates.recv(), if capture.submit.is_some() => Input::Update(update),
        }
    }

    fn begin(
        &mut self,
        event: Ev,
        talk: Talk,
        tap_to_talk: bool,
        deps: &SessionDeps,
        reply: Option<tasks::Reply>,
        destination: Destination,
    ) {
        let started_at = Instant::now();
        let settings = deps.settings.read().unwrap();
        let live_words = settings.pill.listening != ListeningStyle::Matrix;
        let route = if reply.is_some() {
            Route::Reply
        } else if talk == Talk::Command {
            Route::Command
        } else if settings.wake_word {
            Route::WakeWord
        } else {
            Route::Auto
        };
        drop(settings);
        let mut machine = Machine::new();
        machine.tap_to_talk = tap_to_talk;
        let (notify, preview) = if matches!(route, Route::Command | Route::Reply) {
            (None, Preview::Command)
        } else {
            let (tx, rx) = oneshot::channel();
            (Some(tx), Preview::Waiting(rx))
        };
        let voice = deps.voice.clone();
        let warm = voice.is_warm();
        let (tx, updates) = mpsc::unbounded_channel();
        let (submit, release) = oneshot::channel::<(Instant, Route)>();
        let marks = Arc::new(CaptureTiming::default());
        let timing_marks = marks.clone();
        let source = match &destination {
            Destination::Local(source, _) => *source,
            #[cfg(target_os = "macos")]
            Destination::Machine(_) => Source::Companion,
        };
        let activation = match source {
            Source::Shortcut if tap_to_talk => Activation::Toggle,
            Source::Shortcut => Activation::Hold,
            _ => Activation::Click,
        };
        let request = Request::new(started_at, source).with_input(activation, trace::Input::Voice);
        let audio = async move {
            voice
                .start_measured(tx, timing_marks.audio.clone())
                .await
                .map_err(Failure::Activation)?;
            let _ = timing_marks.ready.set(Instant::now());
            timing::record_voice(Metric::Activation, started_at.elapsed(), warm);
            let (sent_at, route) = release
                .await
                .map_err(|_| Failure::Activation(Error::new("Voice gesture ended")))?;
            let result = voice.stop().await.map_err(Failure::Recognition)?;
            if matches!(&result, StopOutcome::Transcript(text) if !text.trim().is_empty()) {
                let _ = timing_marks.final_text.set(Instant::now());
                timing::record_voice(Metric::Recognition, sent_at.elapsed(), warm);
            }
            Ok::<_, Failure>((result, route))
        };
        let job = match destination {
            Destination::Local(_, activity) => {
                let local = origin(deps.settings.clone(), reply.is_none(), activity, notify);
                CaptureJob::Local(Box::pin(async move {
                    let routing = async {
                        let result = local.await;
                        timing::record_voice(Metric::CommandRouting, started_at.elapsed(), warm);
                        result
                    };
                    let (origin, (outcome, route)) = tokio::try_join!(routing, audio)?;
                    origin.resolve(outcome, route).await
                }))
            }
            #[cfg(target_os = "macos")]
            Destination::Machine(result) => {
                let settings = deps.settings.clone();
                CaptureJob::Machine {
                    result,
                    job: Box::pin(async move {
                        machine_access(settings.clone()).await?;
                        let (outcome, _) = audio.await?;
                        machine_access(settings).await?;
                        Ok(outcome)
                    }),
                }
            }
        };
        // A release can queue during the initial foreground lookup. Count
        // that cost in activation latency, not as time spent holding Talk.
        let armed_at = Instant::now();
        machine.on(
            event,
            armed_at,
            reply.is_some(),
            reply.is_some_and(|r| r.answering),
        );
        let capture = Capture {
            reply,
            request,
            marks,
            machine,
            route,
            solo_held: event == Ev::SoloDown,
            partial: String::new(),
            preview,
            live_words,
            started_at,
            warm,
            // Solo modifier presses can still turn into e.g. Alt+Tab. Wait
            // for a clean release or a sustained hold before cueing the mic.
            provisional_until: (event == Ev::SoloDown)
                .then(|| armed_at + Duration::from_millis(120)),
            sent_at: None,
            submit: Some(submit),
            updates,
            job,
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
        if event == Ev::Up {
            capture.solo_held = false;
        }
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
            capture.request.trace.origin.as_mut().unwrap().activation = Activation::Tap;
        }
        for action in actions {
            match action {
                Act::LockNow => {
                    capture.sent_at = None;
                    capture.request.trace.origin.as_mut().unwrap().activation =
                        Activation::DoubleTap;
                    deps.overlay.set(capture.listening());
                }
                Act::Stop(_) => {
                    let sent_at = *capture.sent_at.get_or_insert(now);
                    if let Some(submit) = capture.submit.take() {
                        let _ = submit.send((sent_at, capture.route));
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

    #[cfg(target_os = "macos")]
    pub(super) fn machine_speech(&self) -> bool {
        matches!(
            self.capture.as_ref().map(|c| &c.job),
            Some(CaptureJob::Machine { .. })
        )
    }

    pub(super) fn discard(&mut self, deps: &SessionDeps) {
        if let Some(capture) = self.capture.take() {
            deps.overlay.set_level(Default::default());
            if capture.provisional_failure.is_none() {
                self.release(deps);
            }
            #[cfg(target_os = "macos")]
            if let CaptureJob::Machine { result, .. } = capture.job {
                let _ = result.send(Err("Recording cancelled.".into()));
                return;
            }
            // An abandoned solo modifier (e.g. Alt+Tab) isn't a request.
            if capture.provisional_until.is_none() {
                capture
                    .into_request()
                    .finish(Status::Cancelled, Verification::NotRun);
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
        mut request: Request,
        voice: Option<Speech>,
    ) {
        let settings = deps.settings.read().unwrap().clone();
        let overlay = deps.overlay.clone();
        let dictations = deps.dictations.clone();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        request.route(TraceRoute::Dictation);
        request.trace.intents.push(Intent::Insert);
        let job = tokio::spawn(async move {
            let mut changed = false;
            let result: Result<(), Failure> = async {
                let target = tokio::select! {
                    biased;
                    _ = token.cancelled() => return Ok(()),
                    target = destination => target?,
                };
                let (words, dictated) = match edit {
                    Edit::Dictate(text) => (
                        dictation::Words::Speech(
                            dictation::remember(text).map_err(Failure::Recognition)?,
                        ),
                        true,
                    ),
                    Edit::Paste(words) => (words, false),
                };
                let app = context::process_name_for_pid(target.pid()).unwrap_or_default();
                let result = target
                    .insert(&words, &settings, token.clone(), &mut request.trace.report)
                    .await;
                if result.is_ok() {
                    request.trace.timing.inserted_ms = Some(request.offset(Instant::now()));
                }
                // Keep words that didn't land too. Paste Last repeats an earlier
                // entry, and a cancelled one isn't wanted.
                if dictated && !token.is_cancelled() {
                    changed = keep(
                        &dictations,
                        &request.trace.id,
                        result.as_deref().unwrap_or_else(|_| words.text()),
                        app,
                        voice.map_or(0, |s| s.duration_ms),
                        result.is_ok(),
                    );
                }
                if let (
                    Some(Speech {
                        sent_at,
                        duration_ms,
                        warm,
                    }),
                    Ok(inserted),
                ) = (voice, &result)
                {
                    timing::record_voice(Metric::Insertion, sent_at.elapsed(), warm);
                    changed |= settings.statistics
                        && crate::storage::events::dictation(
                            inserted.split_whitespace().count(),
                            duration_ms,
                        );
                }
                result.map(drop).map_err(|e| {
                    Failure::Delivery(if voice.is_some() {
                        dictation::retry(e, &settings)
                    } else {
                        e
                    })
                })
            }
            .await;
            let status = if token.is_cancelled() {
                Status::Cancelled
            } else {
                result
                    .as_ref()
                    .err()
                    .map_or(Status::Completed, Failure::status)
            };
            let verification = if request.trace.timing.inserted_ms.is_some() {
                Verification::Inserted
            } else {
                Verification::Unconfirmed
            };
            request.finish(status, verification);
            if changed {
                overlay.history_changed();
            }
            result
        });
        self.delivery = Some(Delivery { cancel, job });
    }
}

impl Session {
    // Unlike a modifier chord, losing the listener or pausing ends even a
    // locked recording. Once submitted, recognition and delivery continue.
    pub(super) fn discard_unsubmitted(&mut self) {
        if self.mic.recording() {
            self.mic.discard(&self.deps);
            self.project(None);
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn record_task(&mut self, source: Source, activity: Option<mpsc::Sender<()>>) {
        if self.machine_target || self.voice_paused || self.mic.busy() || self.answers.busy() {
            return;
        }
        self.stop_preview();
        self.mic.begin(
            Ev::Down,
            Talk::Command,
            true,
            &self.deps,
            None,
            Destination::Local(source, activity),
        );
        if let Some(capture) = &mut self.mic.capture {
            capture.route = Route::Task;
        }
    }

    pub(super) fn start_from_surface(
        &mut self,
        source: Source,
        command: bool,
        activity: Option<mpsc::Sender<()>>,
    ) {
        #[cfg(target_os = "macos")]
        if self.machine_target {
            return;
        }
        if self.voice_paused || self.mic.busy() || !self.tasks.is_empty() || self.answers.busy() {
            return;
        }
        self.stop_preview();
        let talk = if command { Talk::Command } else { Talk::Agent };
        self.mic.begin(
            Ev::Down,
            talk,
            true,
            &self.deps,
            None,
            Destination::Local(source, activity),
        );
    }

    #[cfg(target_os = "macos")]
    pub(super) fn machine_speech(&mut self, result: oneshot::Sender<Result<String, String>>) {
        if self.voice_paused {
            let _ = result.send(Err("Voice is paused.".into()));
            return;
        }
        if self.mic.busy() || !self.tasks.is_empty() || self.answers.busy() {
            let _ = result.send(Err("Haste is busy. Try again when it’s idle.".into()));
            return;
        }
        self.stop_preview();
        self.notice = None;
        self.mic.begin(
            Ev::Down,
            Talk::Command,
            true,
            &self.deps,
            None,
            Destination::Machine(result),
        );
    }

    pub(super) fn dictate_now(&mut self, body: &str, request: Request) {
        self.edit_now(dictation_text(body).map(Edit::Dictate), None, request);
    }

    fn edit_now(
        &mut self,
        edit: Result<Edit, Failure>,
        activity: Option<mpsc::Sender<()>>,
        mut request: Request,
    ) {
        if self.mic.owns_pill() {
            return;
        }
        let edit = match edit {
            Ok(edit) => edit,
            Err(error) => return self.error(error),
        };
        request.trace.mode = trace::Mode::Dictate;
        let destination = origin(self.deps.settings.clone(), false, activity, None);
        self.deps.overlay.set(PillState::Thinking);
        self.mic.deliver(
            &self.deps,
            async move { destination.await?.target().await },
            edit,
            request,
            None,
        );
    }

    pub(super) fn hotkey(&mut self, hotkey: HotkeyEvent, activity: Option<mpsc::Sender<()>>) {
        let (edge, talk) = match hotkey {
            HotkeyEvent::Kill => return self.kill(),
            #[cfg(target_os = "macos")]
            HotkeyEvent::Cancel if self.mic.machine_speech() => {
                return self.command(SessionCommand::Cancel)
            }
            HotkeyEvent::Cancel => return self.discard_unsubmitted(),
            #[cfg(target_os = "macos")]
            HotkeyEvent::Unavailable => return self.discard_unsubmitted(),
            _ if self.voice_paused => return,
            #[cfg(target_os = "macos")]
            _ if self.machine_target || self.mic.machine_speech() => return,
            HotkeyEvent::PasteLast => {
                if self.mic.owns_pill() {
                    return;
                }
                self.interrupt_answer();
                let edit = dictation::take_for_paste()
                    .map_err(Failure::Delivery)
                    .and_then(|words| words.map(Edit::Paste).ok_or(Failure::NothingToPaste));
                let request = Request::new(Instant::now(), Source::Shortcut)
                    .with_input(Activation::Press, trace::Input::Paste);
                return self.edit_now(edit, activity, request);
            }
            HotkeyEvent::Down(talk) => (Ev::Down, talk),
            HotkeyEvent::SoloDown(talk) => (Ev::SoloDown, talk),
            HotkeyEvent::Discard(talk) => (Ev::Discard, talk),
            HotkeyEvent::Up(talk) => (Ev::Up, talk),
        };
        if let Some(capture) = &mut self.mic.capture {
            if capture.submit.is_some() {
                // Adding Command to a held Option is one gesture, not a
                // second tap. Keep the original audio, editor and reply.
                if capture.solo_held && talk == Talk::Command && edge == Ev::SoloDown {
                    if capture.route != Route::Reply {
                        capture.route = Route::Command;
                        capture.preview = Preview::Command;
                        self.deps.overlay.set(capture.listening());
                    }
                    return;
                }
                self.mic.edge(edge, &self.deps);
                if !self.mic.owns_pill() {
                    self.project(None);
                }
            }
        } else if self.mic.delivery.is_none() && matches!(edge, Ev::Down | Ev::SoloDown) {
            self.interrupt_answer();
            let reply = self.tasks.take_reply();
            let tap = self.deps.settings.read().unwrap().tap_to_talk;
            self.mic.begin(
                edge,
                talk,
                tap,
                &self.deps,
                reply,
                Destination::Local(Source::Shortcut, activity),
            );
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
            Input::Preview(preview) => {
                let capture = self.mic.capture.as_mut().unwrap();
                capture.preview = preview;
                if matches!(capture.preview, Preview::Command)
                    || (matches!(capture.preview, Preview::Dictation)
                        && !capture.partial.is_empty())
                {
                    self.deps.overlay.set(capture.listening());
                }
            }
            Input::Update(VoiceUpdate::Partial(text)) => {
                let capture = self.mic.capture.as_mut().unwrap();
                if text.trim().is_empty() || capture.partial == text {
                    return;
                }
                if capture.partial.is_empty() {
                    capture.request.trace.timing.first_partial_ms =
                        Some(capture.request.offset(Instant::now()));
                    timing::record_voice(
                        Metric::FirstWord,
                        capture.started_at.elapsed(),
                        capture.warm,
                    );
                }
                capture.partial = text;
                if matches!(capture.preview, Preview::Dictation) {
                    self.deps.overlay.set(capture.listening());
                }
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
                    // The words appearing in the field are the confirmation.
                    Ok(()) => self.project(None),
                    Err(e) => self.error(e),
                }
            }
            Input::ConfirmedFailure => {
                let mut capture = self.mic.capture.take().unwrap();
                let failure = capture.provisional_failure.take().unwrap();
                capture
                    .into_request()
                    .finish(failure.status(), Verification::NotRun);
                self.error(failure);
            }
            #[cfg(target_os = "macos")]
            Input::MachineFinal(outcome) => {
                let CaptureJob::Machine { result, .. } = self.mic.capture.take().unwrap().job
                else {
                    unreachable!()
                };
                self.deps.overlay.set_level(Default::default());
                let words = match outcome {
                    Ok(StopOutcome::Transcript(text)) if !text.trim().is_empty() => Ok(text),
                    Ok(_) => Err("No speech detected. Try again.".into()),
                    Err(error) => {
                        self.mic.release(&self.deps);
                        Err(error.message())
                    }
                };
                let _ = result.send(words);
                self.project(None);
            }
            Input::Final(result) => {
                let mut capture = self.mic.capture.take().unwrap();
                self.deps.overlay.set_level(Default::default());
                let spoken = match result {
                    Ok(Some(spoken)) => spoken,
                    Ok(None) => {
                        capture
                            .into_request()
                            .finish(Status::Silent, Verification::NotRun);
                        return self.project(None);
                    }
                    Err(error @ Failure::Field(_)) => {
                        capture
                            .into_request()
                            .finish(error.status(), Verification::NotRun);
                        return self.error(error);
                    }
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
                        capture
                            .into_request()
                            .finish(error.status(), Verification::NotRun);
                        return self.error(error);
                    }
                };
                let sent_at = capture.sent_at.unwrap_or_else(Instant::now);
                let duration_ms = sent_at
                    .saturating_duration_since(capture.started_at)
                    .as_millis() as u64;
                let reply = capture.reply;
                let warm = capture.warm;
                let mut request = capture.into_request();
                match spoken {
                    Spoken::Unplaced { text, app, failure } => {
                        request.route(TraceRoute::Dictation);
                        request.trace.intents.push(Intent::Insert);
                        // Paste Last can still put these words where they belong.
                        let kept = dictation::remember(text).is_ok_and(|text| {
                            keep(
                                &self.deps.dictations,
                                &request.trace.id,
                                &text,
                                app,
                                duration_ms,
                                false,
                            )
                        });
                        request.finish(Status::Unplaced, Verification::NotRun);
                        if kept {
                            self.deps.overlay.history_changed();
                        }
                        self.error(match failure {
                            Failure::Field(mut e) if kept => {
                                e.fix = Some("Your words are saved in History → Dictation.".into());
                                Failure::Field(e)
                            }
                            failure => failure,
                        });
                    }
                    Spoken::Insert(text, target) => {
                        let speech = Speech {
                            sent_at,
                            duration_ms,
                            warm,
                        };
                        self.mic.deliver(
                            &self.deps,
                            std::future::ready(Ok(target)),
                            Edit::Dictate(text),
                            request,
                            Some(speech),
                        );
                    }
                    Spoken::Request(text, window) => {
                        if let Some(reply) = reply {
                            request.route(TraceRoute::Reply);
                            self.direct(reply, text, request);
                        } else {
                            self.start(text, window.unwrap(), sent_at, Some(request));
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
            "Haste, open Spotify",
            "Paste list applications",
            "What time is it?",
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(origin(Some(42)).resolve(speech.clone(), Route::Auto).await,
                Ok(Some(Spoken::Insert(text, 42))) if &*text == phrase)
            );
            assert!(matches!(origin(None).resolve(speech, Route::Auto).await,
                Ok(Some(Spoken::Request(text, Some(_)))) if text == phrase));
        }
        let literal = StopOutcome::Transcript("Haste, dictate private words".into());
        assert!(
            matches!(origin(Some(42)).resolve(literal.clone(), Route::Auto).await,
            Ok(Some(Spoken::Insert(text, 42))) if &*text == "Haste, dictate private words")
        );
        assert!(matches!(
            origin(None).resolve(literal, Route::Auto).await,
            Ok(Some(Spoken::Unplaced { .. }))
        ));
        let command = StopOutcome::Transcript("Haste, open Spotify".into());
        assert!(
            matches!(origin(Some(42)).resolve(command, Route::WakeWord).await,
            Ok(Some(Spoken::Request(text, _))) if conversation::classify(&text, false).1 == "open Spotify")
        );
        let lost: Origin<u64> = Origin {
            window: Some(WindowContext::unknown()),
            field: Probe::Changed,
        };
        assert!(matches!(
            lost.resolve(StopOutcome::Transcript("Open Spotify".into()), Route::Auto)
                .await,
            Ok(Some(Spoken::Unplaced { .. }))
        ));
        for (phrase, expected) in [
            ("Dictate Haste, open Spotify", "Haste, open Spotify"),
            ("Haste, dictate yes", "yes"),
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(origin(Some(42)).resolve(speech.clone(), Route::Reply).await,
                Ok(Some(Spoken::Insert(text, 42))) if &*text == expected)
            );
            assert!(matches!(
                origin(None).resolve(speech, Route::WakeWord).await,
                Ok(Some(Spoken::Unplaced { text, .. })) if &*text == expected
            ));
        }
    }

    #[tokio::test]
    async fn home_starts_work_without_inserting_or_dispatching_dictation() {
        let origin = || Origin {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(async { Ok(Some(42u64)) })),
        };
        let task = StopOutcome::Transcript("Open Spotify".into());
        assert!(matches!(origin().resolve(task, Route::Task).await,
            Ok(Some(Spoken::Request(text, _))) if text == "Open Spotify"));
        for text in ["Dictate open Spotify", "Haste, dictate cancel"] {
            let speech = StopOutcome::Transcript(text.into());
            assert!(matches!(
                origin().resolve(speech, Route::Task).await,
                Err(Failure::Field(_))
            ));
        }
    }

    #[tokio::test]
    async fn explicit_command_bypasses_the_field_but_never_forces_dictation_to_a_model() {
        let origin = || Origin::<u64> {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(std::future::pending())),
        };
        let speech = StopOutcome::Transcript("What time is it?".into());
        assert!(matches!(origin().resolve(speech, Route::Command).await,
            Ok(Some(Spoken::Request(text, _))) if text == "What time is it?"));
        let speech = StopOutcome::Transcript("Dictate open Spotify".into());
        let lost = Origin::<u64> {
            window: None,
            field: Probe::Changed,
        };
        assert!(matches!(lost.resolve(speech, Route::Command).await,
            Ok(Some(Spoken::Unplaced { text, .. })) if &*text == "open Spotify"));
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn without_accessibility_only_explicit_commands_can_bypass_the_field() {
        let origin = || Origin::<u64> {
            window: Some(WindowContext::unknown()),
            field: Probe::NoAccessibility,
        };
        let speech = StopOutcome::Transcript("Open Spotify".into());
        assert!(matches!(
            origin().resolve(speech.clone(), Route::Auto).await,
            Err(Failure::Field(_))
        ));
        assert!(matches!(
            origin().resolve(speech, Route::Command).await,
            Ok(Some(Spoken::Request(_, _)))
        ));
    }

    #[tokio::test]
    async fn a_misheard_name_runs_only_a_complete_command() {
        let editor = || Origin {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(async { Ok(Some(42)) })),
        };
        for (phrase, command) in [
            ("Paste list applications", "list applications"),
            ("Taste, pause Spotify.", "pause Spotify."),
            ("Hayes, list my tabs in Brave", "list my tabs in Brave"),
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(editor().resolve(speech, Route::WakeWord).await,
                Ok(Some(Spoken::Request(text, Some(_)))) if text == command),
                "{phrase}"
            );
        }
        for phrase in [
            "Paste this into the doc",
            "Paste",
            "Hayes wrote the report",
            "Taste is subjective",
            "List my tabs in Brave",
            "List applications",
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(editor().resolve(speech, Route::WakeWord).await,
                Ok(Some(Spoken::Insert(text, 42))) if &*text == phrase),
                "{phrase}"
            );
        }
    }

    #[tokio::test]
    async fn uncertain_editor_keeps_even_command_phrases_local_unless_addressed() {
        let origin = || Origin::<u64> {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(async {
                Err(Error::new(context::UNCERTAIN_EDITOR))
            })),
        };
        for (phrase, expected) in [
            ("Dictation test", "Dictation test"),
            ("What time is it?", "What time is it?"),
            ("Open Spotify", "Open Spotify"),
            ("Paste list applications", "Paste list applications"),
            ("Dictate Haste, open Spotify", "Haste, open Spotify"),
        ] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(matches!(origin().resolve(speech, Route::Auto).await,
                Ok(Some(Spoken::Unplaced { text, .. })) if &*text == expected));
        }
        let speech = StopOutcome::Transcript("Haste, open Spotify".into());
        assert!(matches!(
            origin().resolve(speech, Route::WakeWord).await,
            Ok(Some(Spoken::Request(_, _)))
        ));
    }

    #[tokio::test]
    async fn without_a_text_box_only_known_commands_run_and_other_words_are_kept() {
        let failed = |message: &'static str| Origin::<u64> {
            window: Some(WindowContext::unknown()),
            field: Probe::Checking(tokio::spawn(async move { Err(Error::new(message)) })),
        };
        for phrase in ["List my tabs in Brave", "What's running?", "Pause Spotify"] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(failed(context::NO_TEXT_BOX).resolve(speech, Route::Auto).await,
                Ok(Some(Spoken::Request(text, _))) if text == phrase),
                "{phrase}"
            );
        }
        for phrase in ["Dictation test", "What is a mutex?", "Tell Sam I'm late"] {
            let speech = StopOutcome::Transcript(phrase.into());
            assert!(
                matches!(failed(context::NO_TEXT_BOX).resolve(speech, Route::Auto).await,
                Ok(Some(Spoken::Unplaced { text, .. })) if &*text == phrase),
                "{phrase}"
            );
        }
        // For example a password field: never run or keep what was said.
        let speech = StopOutcome::Transcript("Pause Spotify".into());
        assert!(matches!(
            failed("This field is protected.")
                .resolve(speech, Route::Auto)
                .await,
            Err(Failure::Field(_))
        ));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    #[ignore = "times the current authorized foreground; no microphone or dispatch"]
    async fn command_route_latency() {
        let settings = Arc::new(RwLock::new(Settings::load()));
        let mut samples = [Duration::ZERO; 21];
        for elapsed in &mut samples {
            let start = Instant::now();
            let route = origin(settings.clone(), true, None, None).await.unwrap();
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
