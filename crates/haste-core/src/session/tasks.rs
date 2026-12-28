use super::*;
use crate::overlay::{SettingsPage, TaskView};
use std::future::poll_fn;
use std::task::Poll;
use tokio::sync::watch;

#[cfg(any(windows, target_os = "macos"))]
pub(crate) mod live;

/// AgentRun writes to this proxy, never to the shared pill. In particular a
/// worker's terminal state must not replace another task or live microphone.
struct TaskOverlay {
    run: u64,
    updates: mpsc::UnboundedSender<Update>,
    desktop: Arc<dyn Overlay>,
}

pub(super) enum Update {
    Activity(u64, PillState),
    #[cfg(any(windows, target_os = "macos"))]
    Control(live::Control),
    Cursor(u64, i64, i64),
    Click(u64, i64, i64),
}

// A confirmation can flash by. A list or an explanation cannot, unless the
// result carries console or network evidence with its own Copy action.
fn is_reading(summary: &str, artifacts: &DevArtifacts) -> bool {
    let evidence = !artifacts.console_errors.is_empty()
        || !artifacts.network_logs.is_empty()
        || !artifacts.screenshots.is_empty()
        || !artifacts.repro_steps.is_empty();
    !evidence
        && (summary.contains('\n')
            || summary.chars().count() > 72
            || artifacts
                .report
                .attempts
                .iter()
                .any(|attempt| attempt.action == "desktop_report"))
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
    #[cfg(any(windows, target_os = "macos"))]
    plan: bool,
    response: Response,
}

enum Response {
    Binary(oneshot::Sender<bool>),
    Choice(Vec<String>, oneshot::Sender<usize>),
}

impl Response {
    fn closed(&self) -> bool {
        match self {
            Self::Binary(tx) => tx.is_closed(),
            Self::Choice(_, tx) => tx.is_closed(),
        }
    }
}

/// A voice reply is bound at arm time, not looked up by selection at key-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reply {
    pub(super) id: u64,
    pub(super) answering: bool,
}

/// The worker half of a reserved task slot. An iPhone submission holds it
/// without opening the desktop or constructing a planner until authorized.
pub(super) struct Launch {
    transcript: String,
    channels: RunChannels,
    paused: watch::Receiver<bool>,
    updates: mpsc::UnboundedSender<Update>,
    config: crate::agent::run::RunConfig,
    remote_review: bool,
}

struct Task {
    run: u64,
    #[cfg(any(windows, target_os = "macos"))]
    receipt: crate::daemon::Request,
    // Opaque UI capability. Rotate whenever a different question is asked,
    // even if its text is identical, so a queued click cannot authorize it.
    id: u64,
    transcript: Option<String>,
    target_window: String,
    model: String,
    started_at: Instant,
    request: Request,
    artifacts: Arc<Mutex<DevArtifacts>>,
    steer: mpsc::UnboundedSender<SteerMsg>,
    #[cfg(target_os = "macos")]
    accepts_drafts: bool,
    pause: watch::Sender<bool>,
    cancel: CancellationToken,
    events: mpsc::UnboundedReceiver<RunEvent>,
    approval: Option<Approval>,
    #[cfg(target_os = "macos")]
    phone: Option<remote_task::Phone>,
    #[cfg(target_os = "macos")]
    chat: bool,
    state: PillState,
}

impl Task {
    #[cfg(target_os = "macos")]
    fn launch_chat(&mut self, deps: &SessionDeps, launch: Launch, command: chat::Command) {
        self.chat = true;
        self.request.route(crate::trace::Route::Website);
        self.transcript = Some("Browser chat".into());
        let settings = deps.settings.read().unwrap();
        let browser = crate::integrations::browser::check_access(&settings.browser, &settings)
            .map(|()| settings.browser.clone());
        tokio::spawn(chat::run(
            command,
            browser,
            self.phone.is_some(),
            launch.channels,
            launch.paused,
            launch.config.max_wall,
        ));
    }

    fn launch(
        &mut self,
        deps: &SessionDeps,
        launch: Launch,
        context: WindowContext,
        plan: Option<crate::brain::Plan>,
    ) {
        if self.transcript.is_some() {
            self.target_window = context.summary();
        }
        let run = AgentRun::with_direct_plan(
            if plan.is_none() {
                deps.model.read().unwrap().clone()
            } else {
                None
            },
            deps.tools.for_task(self.artifacts.clone()),
            deps.gate.clone(),
            Arc::new(TaskOverlay {
                run: self.run,
                updates: launch.updates,
                desktop: deps.overlay.clone(),
            }),
            launch.config,
            launch.transcript,
            context,
            launch.channels,
            plan,
        )
        .with_artifacts(self.artifacts.clone())
        .with_pause(launch.paused);
        let run = if launch.remote_review {
            run.with_remote_review()
        } else {
            run.with_plan_review()
        };
        #[cfg(target_os = "macos")]
        {
            self.accepts_drafts = self.phone.is_none() && run.supports_follow_up();
            if let Some(phone) = &mut self.phone {
                phone.workflow_receipt = launch.remote_review && run.has_workflow_receipt();
            }
        }
        run.describe_route(&mut self.request);
        self.model = run.model_id().to_owned();
        let work = run.run();
        #[cfg(any(windows, target_os = "macos"))]
        let work = crate::daemon::scope(Some(&self.receipt), work);
        tokio::spawn(work);
    }

    fn take_approval(&mut self) -> Option<Approval> {
        let approval = self.approval.take()?;
        #[cfg(target_os = "macos")]
        self.receipt.progress(if *self.pause.borrow() {
            "paused"
        } else {
            "running"
        });
        #[cfg(target_os = "macos")]
        if let Some(phone) = &self.phone {
            phone.approval.send_replace(false);
        }
        Some(approval)
    }

    fn pending(&self) -> Option<&Approval> {
        self.approval.as_ref().filter(|a| !a.response.closed())
    }

    fn decide(&mut self, yes: bool) -> bool {
        if !matches!(
            self.pending().map(|a| &a.response),
            Some(Response::Binary(_))
        ) {
            return false;
        }
        let Some(Approval {
            response: Response::Binary(tx),
            ..
        }) = self.take_approval()
        else {
            return false;
        };
        self.state = PillState::Thinking;
        tx.send(yes).is_ok()
    }

    fn choose(&mut self, index: usize) -> bool {
        if !matches!(self.pending().map(|a| &a.response), Some(Response::Choice(options, _)) if index < options.len())
        {
            return false;
        }
        let Some(Approval {
            response: Response::Choice(_, tx),
            ..
        }) = self.take_approval()
        else {
            return false;
        };
        self.state = PillState::Thinking;
        tx.send(index).is_ok()
    }

    fn stop(&mut self) {
        self.cancel.cancel();
        if let Some(Approval {
            response: Response::Binary(tx),
            ..
        }) = self.take_approval()
        {
            let _ = tx.send(false);
        }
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
            if let Some(Approval {
                response: Response::Choice(_, _),
                ..
            }) = self.pending()
            {
                // Never infer a folder, account or installation decision from “yes”.
                if is_cancel_phrase(&text) {
                    self.stop();
                    return true;
                }
                return false;
            }
            if let Some(yes) = parse_decision(&text) {
                return self.decide(yes);
            }
        }
        if is_cancel_phrase(&text) {
            self.stop();
            return true;
        }
        self.steer(text)
    }

    #[cfg(target_os = "macos")]
    fn can_follow_up(&self) -> bool {
        self.accepts_drafts
            && self.pending().is_none()
            && !self.cancel.is_cancelled()
            && !self.steer.is_closed()
    }

    #[cfg(windows)]
    fn can_follow_up(&self) -> bool {
        false
    }

    fn steer(&mut self, text: String) -> bool {
        // Queue the instruction before withdrawing approval. Dispatch gives
        // steering priority when both channels become ready together.
        if self.steer.send(SteerMsg::Steer(text)).is_err() {
            return false;
        }
        self.take_approval();
        self.state = PillState::Thinking;
        true
    }

    fn title(&self) -> String {
        let title = self.transcript.as_deref().unwrap_or("Clipboard action");
        #[cfg(target_os = "macos")]
        if self.phone.is_some() {
            return format!("iPhone: {title}");
        }
        title.to_owned()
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
        let mut request = self.request;
        let id = request.trace.id.clone();
        #[cfg(any(windows, target_os = "macos"))]
        self.receipt.finish_task(&outcome, Some(&id));
        #[cfg(target_os = "macos")]
        if let Some(phone) = self.phone {
            phone.finish(&outcome, first.is_some());
        }
        let result = match &outcome {
            RunOutcome::Done { .. } => Status::Completed,
            RunOutcome::Cancelled => Status::Cancelled,
            RunOutcome::Question { .. } => Status::Clarification,
            RunOutcome::Limit { .. } => Status::Limit,
            _ if request.trace.route == crate::trace::Route::Clarify => Status::Clarification,
            RunOutcome::Stuck { .. } => Status::Blocked,
            RunOutcome::Error { .. } => Status::Failed,
        };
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
        if let (Some(elapsed), Some(warm)) = (first_action, request.trace.warm) {
            crate::timing::record_voice(crate::timing::Metric::FirstAction, elapsed, warm);
        }
        let mut entry = HistoryEntry {
            id,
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
        request.trace.timing.first_action_ms = first.map(|at| request.offset(at));
        request.trace.report = entry.artifacts.report.clone();
        let evidence = request.trace.evidence(result);
        request.finish(result, evidence);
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
        request: Request,
    ) -> Result<(), Failure> {
        let (task, launch) = self.reserve(
            deps,
            updates,
            transcript,
            started_at,
            request,
            CancellationToken::new(),
        )?;
        #[cfg(any(windows, target_os = "macos"))]
        {
            task.receipt = crate::daemon::Request::desktop();
            task.receipt.executing();
        }
        #[cfg(target_os = "macos")]
        if let Some(command) = chat::parse(&launch.transcript) {
            task.launch_chat(deps, launch, command);
            return Ok(());
        }
        task.launch(deps, launch, context, None);
        Ok(())
    }

    fn reserve(
        &mut self,
        deps: &SessionDeps,
        updates: mpsc::UnboundedSender<Update>,
        transcript: String,
        started_at: Instant,
        request: Request,
        cancel: CancellationToken,
    ) -> Result<(&mut Task, Launch), Failure> {
        let config = {
            let settings = deps.settings.read().unwrap();
            if !self.has_room(&settings) {
                drop(settings);
                request.finish(Status::Busy, Verification::NotRun);
                return Err(Failure::TaskLimit);
            }
            settings.limits.to_run_config()
        };
        self.serial += 1;
        let id = self.serial;
        let (steer, commands) = mpsc::unbounded_channel();
        let (pause, paused) = watch::channel(false);
        let (tx, events) = mpsc::unbounded_channel();
        self.live.push(Task {
            run: id,
            #[cfg(any(windows, target_os = "macos"))]
            receipt: crate::daemon::Request::borrowed(None),
            id,
            transcript: (!mentions_clipboard(&transcript)).then(|| {
                if AgentRun::account_request(&transcript) {
                    "Account access".to_owned()
                } else {
                    transcript.clone()
                }
            }),
            target_window: String::new(),
            model: String::new(),
            started_at,
            request,
            artifacts: Arc::new(Mutex::new(DevArtifacts::default())),
            steer,
            #[cfg(target_os = "macos")]
            accepts_drafts: false,
            pause,
            cancel: cancel.clone(),
            events,
            approval: None,
            #[cfg(target_os = "macos")]
            phone: None,
            #[cfg(target_os = "macos")]
            chat: false,
            state: PillState::Thinking,
        });
        self.selected = Some(id);
        let launch = Launch {
            transcript,
            channels: RunChannels {
                steer: commands,
                events: tx,
                cancel,
            },
            paused,
            updates,
            config,
            remote_review: false,
        };
        Ok((self.live.last_mut().unwrap(), launch))
    }

    #[cfg(target_os = "macos")]
    pub(super) fn remote(
        &mut self,
        deps: &SessionDeps,
        updates: &mpsc::UnboundedSender<Update>,
        request: RemoteTask,
        capture: fn(&[String]) -> Result<WindowContext>,
    ) -> bool {
        let RemoteTask {
            activity,
            review_plans,
            text,
            cancel,
            approval,
            result,
        } = request;
        if cancel.is_cancelled() || result.is_closed() || text.trim().is_empty() {
            let _ = result.send(Err("No task was started on your Mac.".into()));
            return false;
        }
        let armed_selection = self.armed.and(self.selected);
        let now = Instant::now();
        let (task, mut launch) = match self.reserve(
            deps,
            updates.clone(),
            text,
            now,
            Request::new(now, Source::Phone),
            cancel.child_token(),
        ) {
            Ok(slot) => slot,
            Err(error) => {
                let _ = result.send(Err(error.summary().into()));
                return false;
            }
        };
        task.receipt = crate::daemon::Request::borrowed(activity);
        if let Some(command) = chat::parse(&launch.transcript) {
            task.phone = Some(remote_task::Phone {
                workflow_receipt: false,
                approval,
                result,
                pending: None,
            });
            task.launch_chat(deps, launch, command);
            if armed_selection.is_some() {
                self.selected = armed_selection;
            }
            return true;
        }
        // An opted-in phone can request a proposal without capturing the Mac's
        // foreground window. Native permission prompts still belong to the Mac.
        if review_plans && task.receipt.activity_id().is_some() {
            task.phone = Some(remote_task::Phone {
                workflow_receipt: false,
                approval,
                result,
                pending: None,
            });
            launch.remote_review = true;
            task.launch(deps, launch, WindowContext::unknown(), None);
            if armed_selection.is_some() {
                self.selected = armed_selection;
            }
            return true;
        }
        if let Some(plan) = remote_task::confirmation_only(&launch.transcript) {
            task.phone = Some(remote_task::Phone {
                workflow_receipt: false,
                approval,
                result,
                pending: None,
            });
            task.launch(deps, launch, WindowContext::unknown(), Some(plan));
            if armed_selection.is_some() {
                self.selected = armed_selection;
            }
            return true;
        }
        let run = task.run;
        let action = if AgentRun::account_request(&launch.transcript) {
            "Review an account request from your iPhone on this Mac?".to_owned()
        } else {
            format!("Run this iPhone request on your Mac? Haste may use desktop context and your model.\n{:?}", launch.transcript)
        };
        let (respond, decision) = oneshot::channel();
        let settings = deps.settings.clone();
        task.phone = Some(remote_task::Phone {
            workflow_receipt: false,
            approval,
            result,
            pending: Some(Box::pin(async move {
                let deadline = now + launch.config.max_wall;
                let context = remote_task::authorize(
                    decision,
                    launch.paused.clone(),
                    &launch.channels.cancel,
                    deadline,
                    settings,
                    capture,
                )
                .await?;
                if launch.channels.cancel.is_cancelled() {
                    return Err(remote_task::ApprovalError::Cancelled);
                }
                launch.config.max_wall = deadline.saturating_duration_since(Instant::now());
                Ok((launch, context))
            })),
        });
        self.ask(run, action, respond, false);
        if armed_selection.is_some() {
            self.selected = armed_selection;
        }
        true
    }

    /// Poll at most 16 independent channels. Finished is sent after cleanup;
    /// a panic closes just this channel and still releases its task slot.
    pub(super) async fn next(&mut self, _deps: &SessionDeps) -> (u64, RunEvent) {
        poll_fn(|cx| {
            for task in &mut self.live {
                #[cfg(target_os = "macos")]
                if let Some(phone) = &mut task.phone {
                    if let Some(pending) = &mut phone.pending {
                        let Poll::Ready(ready) = pending.as_mut().poll(cx) else {
                            continue;
                        };
                        phone.pending = None;
                        match ready {
                            Ok((launch, context)) => task.launch(_deps, launch, context, None),
                            Err(error) => {
                                return Poll::Ready((
                                    task.run,
                                    RunEvent::Finished {
                                        outcome: error.into(),
                                        steps: Vec::new(),
                                        first_action: None,
                                    },
                                ));
                            }
                        }
                    }
                }
                if let Poll::Ready(event) = task.events.poll_recv(cx) {
                    #[cfg(target_os = "macos")]
                    if event.is_none() {
                        // A failed worker cannot tell us whether it dispatched.
                        // Never report it as a known block.
                        if let Some(phone) = task.phone.take() {
                            phone.approval.send_replace(false);
                        }
                    }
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
        deps: &SessionDeps,
    ) -> Option<PillState> {
        match event {
            RunEvent::Choice {
                prompt,
                options,
                share,
                respond,
            } => {
                self.request(run, prompt, Response::Choice(options, respond), share);
            }
            RunEvent::ReviewPlan { action, respond } => self.ask(run, action, respond, true),
            RunEvent::NeedsApproval { action, respond } => {
                #[cfg(target_os = "macos")]
                let action = if self
                    .live
                    .iter()
                    .any(|task| task.run == run && task.phone.is_some())
                {
                    format!("iPhone: {action}")
                } else {
                    action
                };
                self.ask(run, action, respond, false)
            }
            RunEvent::Finished {
                outcome,
                steps,
                first_action,
            } => {
                let task = self.remove(run)?;
                #[cfg(target_os = "macos")]
                if task.chat {
                    task.receipt.finish_task(&outcome, None);
                    let status = match &outcome {
                        RunOutcome::Done { .. } => Status::Completed,
                        RunOutcome::Cancelled => Status::Cancelled,
                        _ => Status::Failed,
                    };
                    task.request.finish(status, Verification::Unconfirmed);
                    // Only this fixed, approved command can share a site response.
                    // Never put prompts, drafts or replies into task history.
                    if let Some(phone) = task.phone {
                        phone.approval.send_replace(false);
                        match &outcome {
                            RunOutcome::Done { summary, .. } => {
                                let _ = phone.result.send(Ok(summary.clone()));
                            }
                            _ if first_action.is_some() => drop(phone.result),
                            _ => {
                                let _ = phone.result.send(Err(outcome.summary_text()));
                            }
                        }
                        return self.is_empty().then(|| outcome.pill());
                    }
                    return self.is_empty().then(|| match outcome {
                        RunOutcome::Done { summary, .. } => PillState::Answer { text: summary },
                        other => other.pill(),
                    });
                }
                let mut terminal = self.is_empty().then(|| match &outcome {
                    // Something to read stays open until it is dismissed.
                    RunOutcome::Done { summary, artifacts } if is_reading(summary, artifacts) => {
                        PillState::Answer {
                            text: summary.clone(),
                        }
                    }
                    outcome => outcome.pill(),
                });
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
                if let Err(error) = deps.append_history(&entry) {
                    eprintln!("Haste: could not save task history: {}", error.message);
                }
                return terminal;
            }
        }
        None
    }

    fn ask(&mut self, run: u64, action: String, respond: oneshot::Sender<bool>, plan: bool) {
        self.request(run, action, Response::Binary(respond), plan);
    }

    fn request(&mut self, run: u64, action: String, response: Response, _plan: bool) {
        let Some(task) = self.live.iter_mut().find(|task| task.run == run) else {
            return;
        };
        if task.cancel.is_cancelled() || response.closed() {
            if let Response::Binary(tx) = response {
                let _ = tx.send(false);
            }
            return;
        }
        self.serial += 1;
        task.id = self.serial;
        task.approval = Some(Approval {
            action,
            response,
            #[cfg(any(windows, target_os = "macos"))]
            plan: _plan,
        });
        #[cfg(any(windows, target_os = "macos"))]
        task.receipt.progress("approval");
        #[cfg(target_os = "macos")]
        if let Some(phone) = &task.phone {
            phone.approval.send_replace(true);
        }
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
            #[cfg(any(windows, target_os = "macos"))]
            Update::Control(request) => return self.act(request),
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
                title: task.title(),
                activity: task.activity(self.armed),
                approval: task.pending().map(|a| a.action.clone()),
                choices: match task.pending().map(|a| &a.response) {
                    Some(Response::Choice(options, _)) => options.clone(),
                    _ => Vec::new(),
                },
                paused: *task.pause.borrow(),
                selected: self.selected == Some(task.run),
                #[cfg(any(windows, target_os = "macos"))]
                can_follow_up: task.can_follow_up(),
                #[cfg(any(windows, target_os = "macos"))]
                stopping: task.cancel.is_cancelled(),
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
            let key = crate::hotkey::shortcut_label(&settings.command_hotkey);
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

    #[cfg(target_os = "macos")]
    pub(super) fn follow_up(&mut self, id: u64, text: String) -> Result<(), Failure> {
        // The UI capability changes with each approval. Never re-resolve a
        // stale address through the current selection or arm a voice reply.
        let task = self
            .live
            .iter_mut()
            .find(|t| t.id == id && t.can_follow_up())
            .ok_or(Failure::ReplyChanged)?;
        if text.trim().is_empty()
            || text.len() > 4096
            || is_cancel_phrase(&text)
            || !task.steer(text)
        {
            return Err(Failure::ReplyChanged);
        }
        if self.armed.is_some_and(|reply| reply.id == id) {
            self.armed = None;
        }
        Ok(())
    }

    pub(super) fn command(&mut self, command: SessionCommand) {
        use SessionCommand::*;
        let id = match command {
            Select(id)
            | SteerTask(id)
            | Pause(id, _)
            | StopTask(id)
            | Decide(id, _)
            | Choose(id, _) => id,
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
                #[cfg(target_os = "macos")]
                if task.pending().is_none() {
                    task.receipt
                        .progress(if paused { "paused" } else { "running" });
                }
            }
            StopTask(_) => task.stop(),
            Choose(_, index) => {
                if task.choose(index) && self.armed.is_some_and(|r| r.id == id) {
                    self.armed = None;
                }
            }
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
