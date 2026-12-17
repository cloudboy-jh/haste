use super::*;
use crate::{control, dictation};
use futures_util::future::BoxFuture;
use std::future::pending;
use tokio::task::JoinHandle;

pub(super) enum Route {
    Task(WindowContext),
    Reply(tasks::Reply),
    Dictate(dictation::Target, control::Reservation, Option<WindowContext>),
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
        Talk::Smart | Talk::Agent => Ok(reply.map_or(Intent::Task, Intent::Reply)),
    }
}

#[cfg(any(windows, test))]
fn verify_focus(press: &context::Press, window: u64, pid: u32) -> Result<()> {
    if window == 0 || pid == 0 || (press.window_id, press.pid) != (window, pid) {
        return Err(Error::new(
            "Focus switched windows. Start again in the intended app.",
        ));
    }
    Ok(())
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
        Talk::Smart => press.or(now),
        Talk::Dictation => press,
    }
    .filter(|p| p.focus != context::Focus::Idle && p.pid != std::process::id());
    let target = if let Some(candidate) = candidate {
        // A negative probe in a different window says nothing about the
        // original field. Never turn a lost edit into a task or a spoken yes.
        if now != Some(candidate) {
            return Err(changed());
        }
        let target = probe()?;
        if current()? != now || (target.is_some() && press.is_none()) {
            return Err(changed());
        }
        if target.is_none() && matches!(candidate.focus, context::Focus::Caret(_)) {
            return Err(Error::new("Cannot verify the focused text field."));
        }
        target
    } else {
        None
    };
    match intent(key, target.is_some(), reply)? {
        Intent::Dictate => {
            let target = target.unwrap();
            #[cfg(windows)]
            verify_focus(&candidate.unwrap(), target.window_id(), target.pid())?;
            let reservation = control::reserve(target.pid())?;
            let fallback = (key == Talk::Smart && target.is_window_fallback()).then(window);
            Ok(Route::Dictate(target, reservation, fallback))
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
    #[cfg(not(windows))]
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
            match &mut route {
                Route::Task(context) | Route::Dictate(_, _, Some(context)) => {
                    context.pointer_display = pointer_display;
                }
                _ => {}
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
    provisional_until: Option<Instant>,
    sent_at: Option<Instant>,
    submit: Option<oneshot::Sender<()>>,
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

/// Only the originating shortcut can lock, release or discard its capture.
/// Each capture owns its update channel, so buffered words cannot leak into
/// the following gesture. Start, inference and polish never block the actor.
#[derive(Default)]
pub(super) struct Mic {
    capture: Option<Capture>,
    cleanup: Option<BoxFuture<'static, Result<()>>>,
    delivery: Option<JoinHandle<Result<()>>>,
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
        if let Some(job) = self.delivery.as_mut() {
            return Input::Delivered(match job.await {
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
        let (tx, updates) = mpsc::unbounded_channel();
        let (submit, release) = oneshot::channel();
        let result = Box::pin(async move {
            let audio = async {
                voice.start(tx).await?;
                release
                    .await
                    .map_err(|_| Error::new("Voice gesture ended"))?;
                voice.stop().await
            };
            tokio::try_join!(destination, audio)
        });
        let capture = Capture {
            key,
            machine,
            partial: String::new(),
            started_at,
            // Solo modifier presses can still turn into e.g. Alt+Tab. Wait
            // for a clean release or a sustained hold before cueing the mic.
            provisional_until: (event == Ev::SoloDown)
                .then(|| started_at + Duration::from_millis(120)),
            sent_at: None,
            submit: Some(submit),
            updates,
            result,
        };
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
        if capture.machine.mode == Mode::TapPending {
            capture.sent_at = Some(now);
        }
        for action in actions {
            match action {
                Act::LockNow => {
                    capture.sent_at = None;
                    deps.overlay.set(capture.listening());
                }
                Act::Stop(_) => {
                    capture.sent_at.get_or_insert(now);
                    if let Some(submit) = capture.submit.take() {
                        let _ = submit.send(());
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
            delivery.abort();
        }
    }

    fn paste(&mut self, deps: &SessionDeps) {
        if self.owns_pill() {
            return;
        }
        let settings = deps.settings.read().unwrap().clone();
        deps.overlay.set(PillState::Thinking);
        self.delivery = Some(tokio::spawn(async move {
            dictation::paste_last(&settings).await
        }));
    }

    fn deliver(
        &mut self,
        deps: &SessionDeps,
        target: dictation::Target,
        reservation: control::Reservation,
        text: String,
        duration_ms: u64,
    ) {
        let settings = deps.settings.read().unwrap().clone();
        self.delivery = Some(tokio::spawn(async move {
            let _reservation = reservation;
            let inserted = target.insert(&text, &settings).await?;
            if settings.statistics {
                crate::events::dictation(inserted.split_whitespace().count(), duration_ms);
            }
            Ok(())
        }));
    }
}

impl Session {
    pub(super) fn hotkey(&mut self, hotkey: HotkeyEvent, activity: Option<mpsc::Sender<()>>) {
        let (key, edge) = match hotkey {
            HotkeyEvent::Kill => return self.kill(),
            HotkeyEvent::PasteLast => {
                self.notice = None;
                self.mic.paste(&self.deps);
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
            let reply = if key == Talk::Dictation {
                None
            } else {
                self.tasks.take_reply()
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
                    Route::Dictate(_target, reservation, Some(fallback))
                        if crate::agent::direct::Plan::parse(&text)
                            .ok()
                            .flatten()
                            .is_some() =>
                    {
                        drop(reservation);
                        self.start(text, fallback, sent_at);
                    }
                    Route::Dictate(target, reservation, _) => {
                        let duration_ms = sent_at
                            .saturating_duration_since(capture.started_at)
                            .as_millis() as u64;
                        self.mic
                            .deliver(&self.deps, target, reservation, text, duration_ms);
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
    fn dictation_checks_the_window_and_process_identity() {
        let press = origin(Surface::App, Focus::Control(42));
        assert!(verify_focus(&press, 41, 7).is_ok());
        assert!(verify_focus(&press, 42, 7).is_err());
        assert!(verify_focus(&press, 41, 8).is_err());
        assert!(verify_focus(&press, 0, 0).is_err());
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
    fn a_global_reply_stays_bound_even_without_a_foreground() {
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
                || panic!("no metadata"),
            );
            assert!(matches!(route, Ok(Route::Reply(found)) if found == reply));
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
            Intent::Reply(reply)
        );
        assert_eq!(
            intent(Talk::Agent, true, Some(reply)).unwrap(),
            Intent::Reply(reply)
        );
        assert!(intent(Talk::Dictation, false, Some(reply)).is_err());
    }

    #[test]
    fn smart_talk_on_haste_window_runs_as_task_instead_of_dictation_error() {
        let own = Some(context::Press {
            window_id: 99,
            pid: std::process::id(),
            thread: 1,
            surface: context::Surface::App,
            focus: context::Focus::Caret(99),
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
    }
}
