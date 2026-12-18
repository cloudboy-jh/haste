use super::*;
use crate::timing::{self, Metric};
use crate::{control, dictation};
use futures_util::future::BoxFuture;
use std::future::{pending, ready, Future};
use tokio::task::JoinHandle;

pub(super) enum Route {
    Task(WindowContext),
    Reply(tasks::Reply),
    Dictate(dictation::Target, control::Reservation),
    Recover(Error),
}

#[derive(PartialEq, Eq, Debug)]
enum Intent {
    Dictate,
    Task,
    Reply(tasks::Reply),
}

fn intent(key: Talk, editable: bool, reply: Option<tasks::Reply>) -> Result<Intent> {
    match key {
        Talk::Dictation | Talk::Smart if editable => Ok(Intent::Dictate),
        Talk::Dictation => Err(Error::new("Select an editable field before dictating.")),
        Talk::Smart => Ok(Intent::Task),
        Talk::Agent => Ok(reply.map_or(Intent::Task, Intent::Reply)),
    }
}

fn resolve(
    key: Talk,
    reply: Option<tasks::Reply>,
    press: Option<context::Press>,
    probe: impl FnOnce() -> Result<Option<dictation::Target>>,
    current: impl Fn() -> Result<Option<context::Press>>,
    window: impl FnOnce() -> WindowContext,
) -> Result<Route> {
    let changed = || Error::new("Focus changed. Start again in the intended field.");
    let now = current()?;
    // A null foreground can be a handoff. Check an emerging editor for
    // safety, but it was never authorized to receive this dictation.
    let candidate = match key {
        Talk::Agent => None,
        Talk::Smart => press.filter(|p| p.focus != context::Focus::Idle).or(now),
        Talk::Dictation => press,
    }
    .filter(|p| p.focus != context::Focus::Idle);
    if candidate.is_some_and(|p| {
        matches!(
            p.focus,
            context::Focus::Control(0) | context::Focus::Caret(0)
        ) || (p.pid == std::process::id() && matches!(p.focus, context::Focus::Caret(_)))
    }) {
        return Err(Error::new("Cannot verify the focused text field."));
    }
    let destination = if let Some(candidate) = candidate.filter(|p| p.pid != std::process::id()) {
        // A negative probe in a different window says nothing about the
        // original field. Never turn a lost edit into a task or a spoken yes.
        if now != Some(candidate) {
            return Err(changed());
        }
        // Don't let a background mutation slip between the snapshot and
        // reservation. A busy non-editor can still originate a command.
        let reservation = control::reserve(candidate.pid);
        let target = probe()?;
        if let Some(target) = target {
            if press != Some(candidate) || !target.matches_press(candidate) {
                return Err(changed());
            }
            // Only a positively identified, permitted field can reach this
            // path. Finish recognition for Paste Last if the edit was lost.
            let reservation = match current() {
                Ok(after) if after == now => reservation,
                _ => Err(changed()),
            };
            Some((target, reservation))
        } else {
            if current()? != now {
                return Err(changed());
            }
            if matches!(candidate.focus, context::Focus::Caret(_)) {
                return Err(Error::new("Cannot verify the focused text field."));
            }
            None
        }
    } else {
        None
    };
    match intent(key, destination.is_some(), reply)? {
        Intent::Dictate => {
            let (target, reservation) = destination.unwrap();
            Ok(match reservation {
                Ok(guard) => Route::Dictate(target, guard),
                Err(error) => Route::Recover(error),
            })
        }
        Intent::Reply(reply) => Ok(Route::Reply(reply)),
        Intent::Task => Ok(Route::Task(if now == press {
            window()
        } else {
            WindowContext::unknown()
        })),
    }
}

/// Capture the origin before audio starts. An absent foreground never makes
/// a window which happens to appear later a dictation destination.
fn route(
    key: Talk,
    settings: &Settings,
    reply: Option<tasks::Reply>,
    activity: Option<mpsc::Sender<()>>,
) -> BoxFuture<'static, Result<Route>> {
    // Explicit steering is already bound to its task. Check privacy when
    // recording starts, without reading any unrelated title or focused field.
    let steering = reply.filter(|_| key == Talk::Agent);
    let press = steering.is_none().then(context::voice_press);
    #[cfg(windows)]
    let pointer_display = crate::workspace::display_for(std::ptr::null_mut(), true);
    #[cfg(target_os = "macos")]
    let pointer_display = crate::workspace::pointer_display();
    #[cfg(not(any(windows, target_os = "macos")))]
    let pointer_display = None;
    let settings = settings.clone();
    Box::pin(async move {
        let press = press.unwrap_or_else(context::voice_press)?;
        if press.is_none() {
            tokio::time::sleep(context::HANDOFF).await;
        }
        tokio::task::spawn_blocking(move || {
            // A discarded modifier can outlive its caller inside a UIA provider.
            let _activity = activity;
            let authorized = context::authorize(press, &settings.excluded_apps)?;
            let mut route = resolve(
                key,
                reply,
                press,
                || dictation::capture(&settings),
                || {
                    let current = context::voice_press()?;
                    if current != press {
                        context::authorize(current, &settings.excluded_apps)?;
                    }
                    Ok(current)
                },
                || authorized.context(),
            )?;
            if let Route::Task(context) = &mut route {
                context.pointer_display = pointer_display;
            }
            Ok(route)
        })
        .await
        .map_err(|_| Error::new("Could not check the focused field"))?
    })
}

struct Capture {
    key: Talk,
    machine: Machine,
    partial: String,
    started_at: Instant,
    warm: bool,
    provisional_until: Option<Instant>,
    sent_at: Option<Instant>,
    submit: Option<oneshot::Sender<Instant>>,
    updates: mpsc::UnboundedReceiver<VoiceUpdate>,
    result: BoxFuture<'static, Result<(Route, StopOutcome)>>,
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
    Final(Result<(Route, StopOutcome)>),
    Released(Result<()>),
    Delivered(Result<()>),
    DeliveryCancelled,
}

struct Delivery {
    cancel: CancellationToken,
    job: JoinHandle<Result<()>>,
}

struct Speech {
    sent_at: Instant,
    duration_ms: u64,
    warm: bool,
}

/// Only the originating shortcut can lock, release or discard its capture.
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
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.submit.is_some() && capture.provisional_until.is_none())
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
                Err(_) => Err(Error::new("Dictation ended unexpectedly")),
            });
        }
        let Some(capture) = &mut self.capture else {
            return pending().await;
        };
        tokio::select! {
            biased;
            result = &mut capture.result => Input::Final(result),
            Some(update) = capture.updates.recv(), if capture.submit.is_some() => Input::Update(update),
        }
    }

    fn begin(
        &mut self,
        key: Talk,
        event: Ev,
        deps: &SessionDeps,
        reply: Option<tasks::Reply>,
        activity: Option<mpsc::Sender<()>>,
    ) {
        let started_at = Instant::now();
        let mut machine = Machine::new();
        let destination = {
            let settings = deps.settings.read().unwrap();
            machine.tap_to_talk = settings.tap_to_talk;
            route(key, &settings, reply, activity)
        };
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
            let audio = async {
                voice.start(tx).await?;
                let sent_at = release
                    .await
                    .map_err(|_| Error::new("Voice gesture ended"))?;
                let result = voice.stop().await?;
                if matches!(&result, StopOutcome::Transcript(text) if !text.trim().is_empty()) {
                    // Exclude a slow UIA probe still running in the other branch.
                    timing::record_voice(Metric::Recognition, sent_at.elapsed(), warm);
                }
                Ok(result)
            };
            tokio::try_join!(destination, audio)
        });
        let capture = Capture {
            key,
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
        };
        timing::listening_started(started_at, warm);
        deps.overlay.set(capture.listening());
        self.capture = Some(capture);
    }

    fn edge(&mut self, event: Ev, deps: &SessionDeps) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        let now = Instant::now();
        if matches!(event, Ev::Up | Ev::Timer) {
            capture.provisional_until = None;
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
                    deps.overlay.set_level(0.0);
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
        if self.capture.take().is_some() {
            deps.overlay.set_level(0.0);
            self.release(deps);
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

    fn paste(&mut self, deps: &SessionDeps, activity: Option<mpsc::Sender<()>>) -> Result<()> {
        if self.owns_pill() {
            return Ok(());
        }
        let text = dictation::last()?;
        // Sample the press here, not later on an arbitrary executor thread.
        let target = route(
            Talk::Dictation,
            &deps.settings.read().unwrap(),
            None,
            activity,
        );
        deps.overlay.set(PillState::Thinking);
        self.deliver(deps, target, text, None);
        Ok(())
    }

    fn deliver(
        &mut self,
        deps: &SessionDeps,
        destination: impl Future<Output = Result<Route>> + Send + 'static,
        text: Arc<str>,
        speech: Option<Speech>,
    ) {
        let settings = deps.settings.read().unwrap().clone();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let job = tokio::spawn(async move {
            let result = async {
                let route = tokio::select! {
                    biased;
                    _ = token.cancelled() => return Err(Error::new("Dictation cancelled")),
                    route = destination => route?,
                };
                let (target, _reservation) = match route {
                    Route::Dictate(target, reservation) => (target, reservation),
                    Route::Recover(error) => return Err(error),
                    Route::Reply(_) | Route::Task(_) => unreachable!(),
                };
                target.insert(&text, &settings, token).await
            }
            .await;
            if let Some(speech) = speech {
                let inserted = result.map_err(|e| dictation::retry(e, &settings))?;
                timing::record_voice(Metric::Insertion, speech.sent_at.elapsed(), speech.warm);
                if settings.statistics {
                    crate::events::dictation(
                        inserted.split_whitespace().count(),
                        speech.duration_ms,
                    );
                }
            } else {
                result?;
            }
            Ok(())
        });
        self.delivery = Some(Delivery { cancel, job });
    }
}

impl Session {
    pub(super) fn hotkey(&mut self, hotkey: HotkeyEvent, activity: Option<mpsc::Sender<()>>) {
        let (key, edge) = match hotkey {
            HotkeyEvent::Kill => return self.kill(),
            HotkeyEvent::PasteLast => {
                self.notice = None;
                if let Err(error) = self.mic.paste(&self.deps, activity) {
                    self.error(error);
                }
                return;
            }
            HotkeyEvent::Down(key) => (key, Ev::Down),
            HotkeyEvent::SoloDown(key) => (key, Ev::SoloDown),
            HotkeyEvent::Discard(key) => (key, Ev::Discard),
            HotkeyEvent::Up(key) => (key, Ev::Up),
        };
        if let Some(capture) = &self.mic.capture {
            if capture.key == key && capture.submit.is_some() {
                self.mic.edge(edge, &self.deps);
                if !self.mic.owns_pill() {
                    self.project(None);
                }
            }
        } else if self.mic.delivery.is_none() && matches!(edge, Ev::Down | Ev::SoloDown) {
            self.notice = None;
            // A pending prompt belongs to its explicitly armed Agent shortcut.
            // Even a cancelled Smart gesture must leave that binding intact.
            let reply = if key == Talk::Agent {
                self.tasks.take_reply()
            } else {
                None
            };
            self.mic.begin(key, edge, &self.deps, reply, activity);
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
            Input::Final(result) => {
                let capture = self.mic.capture.take().unwrap();
                self.deps.overlay.set_level(0.0);
                let (route, text) = match result {
                    Ok((route, StopOutcome::Transcript(text))) if !text.trim().is_empty() => {
                        (route, text)
                    }
                    Ok(_) => return self.project(None),
                    Err(error) => {
                        self.mic.release(&self.deps);
                        return self.error(error);
                    }
                };
                let sent_at = capture.sent_at.unwrap_or_else(Instant::now);
                match route {
                    Route::Dictate(..) | Route::Recover(_) => {
                        let text = match dictation::remember(&text) {
                            Ok(text) => text,
                            Err(error) => return self.error(error),
                        };
                        let speech = Speech {
                            sent_at,
                            duration_ms: sent_at
                                .saturating_duration_since(capture.started_at)
                                .as_millis() as u64,
                            warm: capture.warm,
                        };
                        self.mic
                            .deliver(&self.deps, ready(Ok(route)), text, Some(speech));
                    }
                    Route::Task(context) => self.start(text, context, sent_at),
                    Route::Reply(reply) => self.direct(reply, text),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use context::{Focus, Press, Surface};

    fn origin(surface: Surface, focus: Focus) -> Press {
        Press {
            window_id: 41,
            pid: 7,
            thread: 9,
            surface,
            focus,
        }
    }

    #[test]
    fn an_unverified_focus_handle_never_starts_a_command() {
        for focus in [Focus::Control(0), Focus::Caret(0)] {
            let press = Some(origin(Surface::App, focus));
            assert!(resolve(
                Talk::Smart,
                None,
                press,
                || panic!("no confirmed focus"),
                || Ok(press),
                WindowContext::unknown,
            )
            .is_err());
        }
    }

    #[test]
    fn no_window_desktop_taskbar_and_unfocused_fullscreen_accept_global_commands() {
        for press in [
            None,
            Some(origin(Surface::Desktop, Focus::Idle)),
            Some(origin(Surface::Taskbar, Focus::Idle)),
            Some(origin(Surface::App, Focus::Idle)),
        ] {
            for key in [Talk::Smart, Talk::Agent, Talk::Dictation] {
                let route = resolve(
                    key,
                    None,
                    press,
                    || panic!("no field"),
                    || Ok(press),
                    WindowContext::unknown,
                );
                if key == Talk::Dictation {
                    assert!(route.is_err());
                } else {
                    assert!(matches!(route, Ok(Route::Task(ctx)) if ctx.pid == 0));
                }
            }
        }
    }

    #[test]
    fn a_new_foreground_neither_blocks_a_command_nor_supplies_its_context() {
        let app = Some(origin(Surface::App, Focus::Control(42)));
        let desktop = Some(origin(Surface::Desktop, Focus::Idle));
        for (key, press, current) in [
            (Talk::Smart, None, app),
            (Talk::Smart, desktop, app),
            (Talk::Agent, app, None),
        ] {
            let route = resolve(
                key,
                None,
                press,
                || Ok(None),
                || Ok(current),
                || panic!("stale metadata"),
            );
            assert!(matches!(route, Ok(Route::Task(ctx)) if ctx.pid == 0));
        }
    }

    #[test]
    fn lost_or_unverified_fields_never_become_commands_or_approvals() {
        let field = Some(origin(Surface::App, Focus::Control(42)));
        let caret = Some(origin(Surface::Desktop, Focus::Caret(43)));
        let other = Some(origin(Surface::App, Focus::Control(44)));
        let approval = tasks::Reply {
            id: 2,
            answering: true,
        };
        for reply in [None, Some(approval)] {
            for (press, current) in [(field, None), (field, other), (caret, caret)] {
                assert!(resolve(
                    Talk::Smart,
                    reply,
                    press,
                    || Ok(None),
                    || Ok(current),
                    WindowContext::unknown,
                )
                .is_err());
            }
            for press in [None, field] {
                assert!(resolve(
                    Talk::Smart,
                    reply,
                    press,
                    || Err(Error::new("protected")),
                    || Ok(field),
                    WindowContext::unknown,
                )
                .is_err());
            }
            assert!(resolve(
                Talk::Smart,
                reply,
                None,
                || panic!("no field"),
                || Err(Error::new("excluded")),
                WindowContext::unknown,
            )
            .is_err());
        }
    }

    #[test]
    fn a_negative_probe_after_losing_the_original_field_is_not_an_approval() {
        let field = Some(origin(Surface::App, Focus::Control(42)));
        let current = std::cell::Cell::new(field);
        let approval = tasks::Reply {
            id: 2,
            answering: true,
        };
        let result = resolve(
            Talk::Smart,
            Some(approval),
            field,
            || {
                current.set(None);
                Ok(None)
            },
            || Ok(current.get()),
            WindowContext::unknown,
        );
        assert!(result.is_err());
    }

    #[test]
    fn only_the_agent_shortcut_can_answer_even_without_a_foreground() {
        let reply = tasks::Reply {
            id: 2,
            answering: true,
        };
        for key in [Talk::Smart, Talk::Agent] {
            let route = resolve(
                key,
                Some(reply),
                None,
                || panic!("no field"),
                || Ok(None),
                WindowContext::unknown,
            );
            if key == Talk::Agent {
                assert!(matches!(route, Ok(Route::Reply(found)) if found == reply));
            } else {
                assert!(matches!(route, Ok(Route::Task(_))));
            }
        }
    }

    #[test]
    fn explicit_dictation_without_a_target_fails_closed() {
        assert!(intent(Talk::Dictation, false, None).is_err());
        assert_eq!(
            intent(Talk::Dictation, true, None).unwrap(),
            Intent::Dictate
        );
        assert_eq!(intent(Talk::Smart, true, None).unwrap(), Intent::Dictate);
        assert_eq!(intent(Talk::Smart, false, None).unwrap(), Intent::Task);
        assert_eq!(intent(Talk::Agent, true, None).unwrap(), Intent::Task);
    }

    #[test]
    fn a_safe_field_beats_even_an_armed_approval_but_explicit_agent_bypasses_it() {
        let reply = tasks::Reply {
            id: 2,
            answering: true,
        };
        assert_eq!(
            intent(Talk::Smart, true, Some(reply)).unwrap(),
            Intent::Dictate
        );
        assert_eq!(
            intent(Talk::Dictation, true, Some(reply)).unwrap(),
            Intent::Dictate
        );
        assert_eq!(
            intent(Talk::Smart, false, Some(reply)).unwrap(),
            Intent::Task
        );
        assert_eq!(
            intent(Talk::Agent, true, Some(reply)).unwrap(),
            Intent::Reply(reply)
        );
        assert!(intent(Talk::Dictation, false, Some(reply)).is_err());
    }

    #[test]
    fn smart_talk_on_haste_window_only_runs_as_a_task_without_a_caret() {
        let own = Some(context::Press {
            window_id: 99,
            pid: std::process::id(),
            thread: 1,
            surface: context::Surface::App,
            focus: context::Focus::Control(99),
        });
        let route = resolve(
            Talk::Smart,
            None,
            own,
            || panic!("own Haste window must not be probed as a dictation field"),
            || Ok(own),
            WindowContext::unknown,
        );
        assert!(matches!(route, Ok(Route::Task(_))));
        let dictated = resolve(
            Talk::Dictation,
            None,
            own,
            || panic!("own Haste window must not be probed as a dictation field"),
            || Ok(own),
            WindowContext::unknown,
        );
        assert!(dictated.is_err());
        let caret = own.map(|press| Press {
            focus: Focus::Caret(99),
            ..press
        });
        assert!(resolve(
            Talk::Smart,
            None,
            caret,
            || panic!("Haste's own text field cannot be targeted"),
            || Ok(caret),
            WindowContext::unknown,
        )
        .is_err());
    }
}
