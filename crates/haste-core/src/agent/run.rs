//! The agent run loop: one task, from transcript to dev artifacts.
//!
//! - deterministic commands skip the model but share dispatch and approval;
//! - desktop planner runs review a tool-free proposal before execution;
//! - every call passes the safety gate before it runs;
//! - steering cancels the in-flight model call, takes a fresh observation and
//!   replans; the kill hotkey cancels outright;
//! - turn, wall-time and output-token limits stop the run cleanly;
//! - repeated identical actions nudge the model, then stop the task as stuck;
//! - a done check re-observes the target before "done" is accepted;
//! - cleanup always runs, releasing whatever Cua Driver held.

mod accounts;
mod desktop;
mod dispatch;
mod evidence;
mod repositories;
mod review;
mod software;
mod workflow;

use crate::agent::model::{ChatMessage, ModelClient, StreamEvent, ToolCall};
use crate::agent::prompt::DEV_TASK_PROMPT;
use crate::agent::tools::ToolRegistry;
use crate::auth::chatgpt::MANAGE_USAGE_URL;
use crate::brain::{Direct, Plan};
use crate::context::WindowContext;
use crate::overlay::{Overlay, PillState};
use crate::safety::{Decision, SafetyGate, TaskPermissions};
use crate::storage::{DevArtifacts, Settings};
use dispatch::Failure;
use evidence::Evidence;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Cap on a single tool result handed back to the model; Cua's bounded reads
/// are smaller, but a full window tree is ~40K chars.
const MODEL_RESULT_LIMIT: usize = 24_000;

#[derive(Debug, Clone)]
pub struct RunConfig {
    pub max_turns: u32,
    pub max_wall: Duration,
    pub max_output_tokens: u64,
    pub max_stuck_nudges: u32,
    pub done_checks: u32,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            max_turns: 12,
            max_wall: Duration::from_secs(90),
            max_output_tokens: 60_000,
            max_stuck_nudges: 2,
            done_checks: 2,
        }
    }
}

#[derive(Debug)]
pub enum SteerMsg {
    Steer(String),
    Cancel,
}

#[derive(Debug)]
pub enum RunEvent {
    Choice {
        prompt: String,
        options: Vec<String>,
        share: bool,
        respond: oneshot::Sender<usize>,
    },
    /// Consent to start a plan, never permission to perform a gated action.
    ReviewPlan {
        action: String,
        respond: oneshot::Sender<bool>,
    },
    NeedsApproval {
        action: String,
        respond: oneshot::Sender<bool>,
    },
    Finished {
        outcome: RunOutcome,
        steps: Vec<String>,
        first_action: Option<Instant>,
    },
}

#[derive(Debug, Clone)]
pub enum RunOutcome {
    Done {
        summary: String,
        artifacts: DevArtifacts,
    },
    Cancelled,
    /// The model needs more detail. This isn't a failure.
    Question {
        text: String,
    },
    Stuck {
        note: String,
    },
    Limit {
        reason: String,
        manage_usage_url: Option<String>,
    },
    Error {
        message: String,
    },
}

impl RunOutcome {
    pub fn status_label(&self) -> &'static str {
        match self {
            RunOutcome::Done { .. } => "done",
            RunOutcome::Cancelled => "cancelled",
            RunOutcome::Question { .. } => "question",
            RunOutcome::Stuck { .. } => "stuck",
            RunOutcome::Limit { .. } => "limit",
            RunOutcome::Error { .. } => "error",
        }
    }

    pub fn summary_text(&self) -> String {
        match self {
            RunOutcome::Done { summary, .. } => summary.clone(),
            RunOutcome::Cancelled => "cancelled".to_string(),
            RunOutcome::Question { text } => text.clone(),
            RunOutcome::Stuck { note } => note.clone(),
            RunOutcome::Limit { reason, .. } => reason.clone(),
            RunOutcome::Error { message } => message.clone(),
        }
    }

    pub(crate) fn pill(&self) -> PillState {
        match self {
            RunOutcome::Done {
                summary, artifacts, ..
            } => PillState::Done {
                summary: summary.clone(),
                artifacts: artifacts.clone(),
            },
            RunOutcome::Cancelled => PillState::Cancelled,
            RunOutcome::Question { text } => PillState::Answer { text: text.clone() },
            RunOutcome::Stuck { note } => PillState::Stuck { note: note.clone() },
            RunOutcome::Limit {
                reason,
                manage_usage_url,
            } => PillState::Limit {
                reason: reason.clone(),
                manage_usage_url: manage_usage_url.clone(),
            },
            RunOutcome::Error { message } => PillState::Error {
                message: message.clone(),
            },
        }
    }
}

pub struct RunChannels {
    pub steer: mpsc::UnboundedReceiver<SteerMsg>,
    pub events: mpsc::UnboundedSender<RunEvent>,
    pub cancel: CancellationToken,
}

pub struct AgentRun {
    model: Option<Arc<dyn ModelClient>>,
    direct: Option<Plan>,
    workflow: Option<workflow::Workflow>,
    plan_error: Option<String>,
    plan_review: bool,
    pub(crate) settings: Settings,
    app: String,
    pause: Option<tokio::sync::watch::Receiver<bool>>,
    isolated: bool,
    permissions: TaskPermissions,
    steps: Vec<String>,
    first_action: Option<Instant>,
    tools: Arc<ToolRegistry>,
    gate: Arc<dyn SafetyGate>,
    overlay: Arc<dyn Overlay>,
    artifacts: Arc<Mutex<DevArtifacts>>,
    config: RunConfig,
    transcript: String,
    context: WindowContext,
    steer: mpsc::UnboundedReceiver<SteerMsg>,
    events: mpsc::UnboundedSender<RunEvent>,
    cancel: CancellationToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    pid: i64,
    window_id: i64,
}

#[derive(Debug, Default, Clone)]
struct ToolCallAcc {
    index: usize,
    id: String,
    name: String,
    args: String,
}

impl AgentRun {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        model: Option<Arc<dyn ModelClient>>,
        tools: Arc<ToolRegistry>,
        gate: Arc<dyn SafetyGate>,
        overlay: Arc<dyn Overlay>,
        config: RunConfig,
        transcript: String,
        context: WindowContext,
        channels: RunChannels,
    ) -> Self {
        Self::with_direct_plan(
            model, tools, gate, overlay, config, transcript, context, channels, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_direct_plan(
        model: Option<Arc<dyn ModelClient>>,
        tools: Arc<ToolRegistry>,
        gate: Arc<dyn SafetyGate>,
        overlay: Arc<dyn Overlay>,
        config: RunConfig,
        transcript: String,
        context: WindowContext,
        channels: RunChannels,
        plan: Option<Plan>,
    ) -> Self {
        let isolated = transcript.strip_prefix("isolated browser: ");
        let workflow = if plan.is_none() && isolated.is_none() {
            workflow::Workflow::parse(&transcript)
        } else {
            None
        };
        let (direct, plan_error) = if workflow.is_some() {
            (None, None)
        } else {
            match plan.map_or_else(
                || crate::brain::understand(&transcript, isolated),
                |plan| Ok(Some(plan)),
            ) {
                Ok(plan) => (plan, None),
                Err(error) => (None, Some(error.message)),
            }
        };
        Self {
            model,
            direct,
            workflow,
            plan_error,
            plan_review: false,
            settings: Settings::load(),
            app: context.process_name.clone(),
            pause: None,
            isolated: isolated.is_some(),
            permissions: TaskPermissions::default(),
            steps: Vec::new(),
            first_action: None,
            tools,
            gate,
            overlay,
            artifacts: Arc::new(Mutex::new(DevArtifacts::default())),
            config,
            transcript,
            context,
            steer: channels.steer,
            events: channels.events,
            cancel: channels.cancel,
        }
    }

    /// Review model-driven work before tools are available. Direct commands
    /// still take the local path, subject to their normal approval policy.
    pub fn with_plan_review(mut self) -> Self {
        self.plan_review |= self.direct.is_none();
        self
    }

    /// An opted-in phone request needs consent even for a direct command.
    pub(crate) fn with_remote_review(mut self) -> Self {
        self.plan_review = true;
        self
    }

    pub fn with_pause(mut self, pause: tokio::sync::watch::Receiver<bool>) -> Self {
        self.pause = Some(pause);
        self
    }

    async fn wait_running(&mut self) {
        if let Some(rx) = &mut self.pause {
            if rx.wait_for(|paused| !*paused).await.is_err() {
                self.cancel.cancel();
            }
        }
    }

    pub fn with_artifacts(mut self, artifacts: Arc<Mutex<DevArtifacts>>) -> Self {
        self.artifacts = artifacts;
        self
    }

    // Only the planner loop consumes new instructions. A direct action can
    // be interrupted, but cannot continue with a revised request.
    #[cfg(target_os = "macos")]
    pub(crate) fn supports_follow_up(&self) -> bool {
        self.workflow.is_none()
            && self.direct.is_none()
            && self.plan_error.is_none()
            && self.model.is_some()
    }

    /// Describe the plan already selected by the interpreter. Never reparse
    /// the transcript for diagnostics or copy tool arguments into a trace.
    pub(crate) fn describe_route(&self, request: &mut crate::trace::Request) {
        use crate::trace::{Intent, Route};
        if let Some(plan) = &self.direct {
            request.trace.plan(plan);
            request.route(request.trace.route);
        } else if let Some(workflow) = self.workflow {
            request.route(Route::Workflow);
            request.trace.intents.push(match workflow {
                workflow::Workflow::Account => Intent::Account,
                workflow::Workflow::Repositories => Intent::Project,
                workflow::Workflow::Software => Intent::Install,
            });
        } else if self.plan_error.is_some() {
            request.route(Route::Clarify);
        } else {
            request.route(Route::Agent);
        }
    }

    pub(crate) fn model_id(&self) -> &str {
        if self.workflow.is_some() || self.direct.is_some() || self.plan_error.is_some() {
            "Haste Direct"
        } else {
            self.model
                .as_ref()
                .map_or("Not connected", |m| m.model_id())
        }
    }

    /// Run one task to an outcome, always cleaning up first.
    pub async fn run(mut self) -> RunOutcome {
        let cancel = self.cancel.clone();
        let limit = self.config.max_wall;
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => RunOutcome::Cancelled,
            _ = tokio::time::sleep(limit) => RunOutcome::Limit {
                reason: format!("Time limit reached ({} s)", limit.as_secs()),
                manage_usage_url: None,
            },
            outcome = self.run_loop() => outcome,
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), self.tools.cleanup()).await;
        let ok = matches!(outcome, RunOutcome::Done { .. });
        if !cfg!(test) {
            let settings = Settings::load();
            if settings.statistics || settings.learning {
                let report = &self.artifacts.lock().unwrap().report;
                if let Err(e) = crate::storage::events::record(&self.app, ok, report, &settings) {
                    eprintln!("Haste: could not save task statistics: {e}");
                }
            }
        }
        self.overlay.set(outcome.pill());
        let _ = self.events.send(RunEvent::Finished {
            outcome: outcome.clone(),
            steps: self.steps,
            first_action: self.first_action,
        });
        outcome
    }

    fn done(&self, summary: String) -> RunOutcome {
        RunOutcome::Done {
            summary,
            artifacts: self.artifacts.lock().unwrap().clone(),
        }
    }

    async fn approval(
        &mut self,
        event: impl FnOnce(oneshot::Sender<bool>) -> RunEvent,
    ) -> Result<bool, SteerMsg> {
        let (respond, decision) = oneshot::channel();
        self.events
            .send(event(respond))
            .map_err(|_| SteerMsg::Cancel)?;
        tokio::select! {
            biased;
            msg = self.steer.recv() => Err(msg.unwrap_or(SteerMsg::Cancel)),
            result = decision => Ok(result.unwrap_or(false)),
        }
    }

    async fn run_loop(&mut self) -> RunOutcome {
        if let Some(message) = self.plan_error.take() {
            self.steps
                .push("Could not identify a safe command. Nothing ran.".into());
            return RunOutcome::Error { message };
        }
        self.wait_running().await;
        if let Some(workflow) = self.workflow.take() {
            return workflow.execute(self).await;
        }
        if let Some(plan) = self.direct.take() {
            if self.plan_review {
                let action = format!("Plan: Run on your Mac: {}", self.transcript);
                if !matches!(
                    self.approval(|respond| RunEvent::ReviewPlan { action, respond })
                        .await,
                    Ok(true)
                ) {
                    return RunOutcome::Cancelled;
                }
                self.wait_running().await;
                if self.cancel.is_cancelled() {
                    return RunOutcome::Cancelled;
                }
            }
            let commands = match plan {
                Plan::Steps(commands) => commands,
                Plan::Apps(names) => return self.open_apps(names).await,
                Plan::Repositories {
                    names,
                    browser,
                    monitor,
                } => {
                    return self.open_projects(names, browser, monitor).await;
                }
            };
            self.steps
                .extend(commands.iter().filter_map(|command| match command {
                    Direct::Local(command) => {
                        Some(format!("Understood: {}", command.description()))
                    }
                    _ => None,
                }));
            let summary = match self.sequence(&commands).await {
                Ok(summary) => summary,
                Err(failure) => return desktop::interrupted(failure),
            };
            if commands.len() > 1
                && self.settings.learning
                && Settings::load().learning
                && !cfg!(test)
            {
                let parts = crate::brain::split_commands(&self.transcript);
                if parts.len() == commands.len() {
                    if let Err(e) = crate::skills::observe(&parts) {
                        eprintln!("Haste: workflow observation failed: {e}");
                    }
                }
            }
            return self.done(summary);
        }
        let Some(model) = self.model.clone() else {
            return RunOutcome::Stuck {
                note: "Connect a provider in Settings → Intelligence for this task.".into(),
            };
        };
        let mut messages = vec![
            ChatMessage::system(DEV_TASK_PROMPT),
            ChatMessage::user(initial_user_message(&self.transcript, &self.context)),
        ];
        let mut review = self
            .plan_review
            .then(|| review::Review::new(&self.transcript));
        let mut steering = None;
        let mut tools = None;
        let mut first_execution = true;
        let mut fallback = false;
        let mut turns: u32 = 0;
        let mut output_tokens: u64 = 0;
        let mut last_fp: Option<String> = None;
        let mut repeat_count: u32 = 0;
        let mut stuck_nudges: u32 = 0;
        let mut done_checks: u32 = 0;
        let mut proof = Evidence::None;
        let mut target: Option<Target> = None;

        'turns: loop {
            self.wait_running().await;
            if self.cancel.is_cancelled() {
                return RunOutcome::Cancelled;
            }
            if turns >= self.config.max_turns {
                return RunOutcome::Limit {
                    reason: format!("turn limit reached ({} turns)", self.config.max_turns),
                    manage_usage_url: None,
                };
            }
            if let Some(text) = steering.take() {
                proof = Evidence::None;
                let instruction = ChatMessage::user(format!("[steering] {text}"));
                if let Some(review) = &mut review {
                    review.approved = false;
                    review.messages.push(instruction.clone());
                }
                messages.push(instruction);
                if review.is_none() {
                    self.refresh_target(&mut messages, target).await;
                }
            }
            turns += 1;
            self.overlay.set(PillState::Thinking);
            let pending = review.as_mut().filter(|r| !r.approved);
            let (request, offered) = if let Some(plan) = &pending {
                (plan.messages.clone(), Vec::new())
            } else {
                let tools = tools.get_or_insert_with(|| {
                    let mut tools = self.tools.specs();
                    tools.retain(|tool| self.isolated == tool.name.starts_with("cdp_"));
                    tools
                });
                let offered = tools
                    .iter()
                    .filter(|tool| {
                        fallback
                            || !self.tools.cua().is_some_and(|c| c.has_tool(&tool.name))
                            || matches!(
                                tool.name.as_str(),
                                "list_windows"
                                    | "get_browser_state"
                                    | "get_window_state"
                                    | "browser_click"
                                    | "browser_type"
                                    | "browser_select"
                            )
                    })
                    .cloned()
                    .collect();
                (messages.clone(), offered)
            };
            // Both kinds of turn share cancellation, limits and usage accounting.
            let mut call = self.artifacts.lock().unwrap().report.start_call();
            let stream = tokio::select! {
                biased;
                _ = self.cancel.cancelled() => return RunOutcome::Cancelled,
                msg = self.steer.recv() => match msg {
                    None | Some(SteerMsg::Cancel) => return RunOutcome::Cancelled,
                    Some(SteerMsg::Steer(text)) => {
                        steering = Some(text);
                        continue 'turns;
                    }
                },
                result = model.chat_stream(request, offered) => result,
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(e) => return error_to_outcome(e),
            };
            let mut text = String::new();
            let mut accs: Vec<ToolCallAcc> = Vec::new();
            let mut plan_complete = false;
            loop {
                tokio::select! {
                    biased;
                    _ = self.cancel.cancelled() => return RunOutcome::Cancelled,
                    msg = self.steer.recv() => match msg {
                        None | Some(SteerMsg::Cancel) => return RunOutcome::Cancelled,
                        Some(SteerMsg::Steer(text)) => {
                            steering = Some(text);
                            continue 'turns;
                        }
                    },
                    event = stream.next() => match event {
                        None => break,
                        Some(Err(e)) => return error_to_outcome(e),
                        Some(Ok(StreamEvent::Text(t))) => {
                            if pending.is_some() && (plan_complete || text.len() + t.len() > review::MAX_BYTES) {
                                return review::invalid();
                            }
                            text.push_str(&t);
                        }
                        Some(Ok(StreamEvent::ToolCallStart { .. } | StreamEvent::ToolCallArgs { .. }))
                            if pending.is_some() => return review::invalid(),
                        Some(Ok(StreamEvent::ToolCallStart { index, id, name })) => {
                            let acc = acc_for(&mut accs, index);
                            if !id.is_empty() {
                                acc.id = id;
                            }
                            if !name.is_empty() {
                                acc.name = name;
                            }
                        }
                        Some(Ok(StreamEvent::ToolCallArgs { index, delta })) => {
                            acc_for(&mut accs, index).args.push_str(&delta);
                        }
                        Some(Ok(StreamEvent::Finish(reason))) => {
                            if pending.is_some() {
                                if !matches!(reason.as_str(), "completed" | "stop") {
                                    return review::invalid();
                                }
                                plan_complete = true;
                            }
                        }
                        Some(Ok(StreamEvent::Usage(usage))) => {
                            let mut artifacts = self.artifacts.lock().unwrap();
                            call.update(&mut artifacts.report, usage, &self.settings);
                            output_tokens = artifacts.report.output_tokens;
                        }
                    },
                }
            }
            drop(stream);

            if output_tokens > self.config.max_output_tokens {
                return RunOutcome::Limit {
                    reason: format!("output token cap reached (~{output_tokens} tokens)"),
                    manage_usage_url: None,
                };
            }

            if let Some(plan) = pending {
                if !plan_complete {
                    return review::invalid();
                }
                if let Some(reason) = text.trim().strip_prefix("NOT DONE:").map(str::trim) {
                    return if reason.ends_with('?') {
                        RunOutcome::Question {
                            text: reason.into(),
                        }
                    } else if reason.is_empty() {
                        review::invalid()
                    } else {
                        RunOutcome::Stuck {
                            note: reason.into(),
                        }
                    };
                }
                let Some(action) = review::action(&text) else {
                    return review::invalid();
                };
                let proposal = ChatMessage::assistant(Some(action.clone()), None);
                plan.messages.push(proposal.clone());
                match self
                    .approval(|respond| RunEvent::ReviewPlan { action, respond })
                    .await
                {
                    Ok(true) => {
                        plan.approved = true;
                        messages.push(proposal);
                        messages.push(ChatMessage::user(
                            "Run only this plan within my request. Stop if the scope must change. Verify the result. This does not approve individual actions.",
                        ));
                        self.wait_running().await;
                        self.refresh_target(&mut messages, target).await;
                    }
                    Ok(false) | Err(SteerMsg::Cancel) => return RunOutcome::Cancelled,
                    Err(SteerMsg::Steer(text)) => steering = Some(text),
                }
                continue;
            }

            let tool_calls: Vec<ToolCall> = accs
                .iter()
                .filter(|a| !a.name.is_empty())
                .map(|a| {
                    ToolCall::function(
                        if a.id.is_empty() {
                            format!("call_{}", a.index)
                        } else {
                            a.id.clone()
                        },
                        a.name.clone(),
                        if a.args.is_empty() {
                            "{}".to_string()
                        } else {
                            a.args.clone()
                        },
                    )
                })
                .collect();
            let assistant_text = if text.trim().is_empty() {
                None
            } else {
                Some(text.trim().to_string())
            };
            messages.push(ChatMessage::assistant(
                assistant_text.clone(),
                if tool_calls.is_empty() {
                    None
                } else {
                    Some(tool_calls.clone())
                },
            ));

            if tool_calls.is_empty() {
                let claim = assistant_text.unwrap_or_default();
                let blocker = claim
                    .strip_prefix("NOT DONE")
                    .map(|reason| reason.trim_start_matches(':').trim());
                let question = blocker.unwrap_or(&claim);
                if question.ends_with('?') && !claim.starts_with("DONE:") {
                    return RunOutcome::Question {
                        text: question.to_owned(),
                    };
                }
                if let Some(note) = blocker {
                    return RunOutcome::Stuck {
                        note: if note.is_empty() {
                            "The task could not be completed.".into()
                        } else {
                            note.into()
                        },
                    };
                }
                let Some(summary) = claim
                    .strip_prefix("DONE:")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return RunOutcome::Stuck {
                        note: if claim.is_empty() {
                            "No result was returned.".into()
                        } else {
                            claim
                        },
                    };
                };
                if proof == Evidence::Observed {
                    return self.done(summary.to_owned());
                }
                if done_checks >= self.config.done_checks
                    || matches!(proof, Evidence::Failed | Evidence::None)
                {
                    return RunOutcome::Stuck {
                        note: "I couldn't verify that the action succeeded.".into(),
                    };
                }
                done_checks += 1;
                messages.push(ChatMessage::user(
                    "Verify the effect on the same target with a fresh read. Do not repeat the action. If you cannot verify it, return NOT DONE: and the blocker."
                ));
                continue;
            }

            let single_lookup = std::mem::take(&mut first_execution)
                && assistant_text.is_none()
                && tool_calls.len() == 1
                && matches!(
                    tool_calls[0].function.name.as_str(),
                    "list_displays" | "browser_tabs"
                );
            let mut calls = tool_calls.into_iter();
            while let Some(tool_call) = calls.next() {
                let name = tool_call.function.name.clone();
                let args: Value = match serde_json::from_str(&tool_call.function.arguments) {
                    Ok(value @ Value::Object(_)) => value,
                    _ => {
                        proof = Evidence::Failed;
                        messages.push(ChatMessage::tool(
                            tool_call.id.clone(),
                            format!("error: `{name}` arguments were not a JSON object"),
                        ));
                        continue;
                    }
                };

                let fp = fingerprint(&name, &args);
                let next_target = target_from_args(&args);
                let result = match self.dispatch(&name, args.clone(), false).await {
                    Ok(result) => {
                        proof.record(&name, &args, &result);
                        if let Some(t) = next_target {
                            target = Some(t);
                        }
                        if single_lookup
                            && !result.trim().is_empty()
                            && (name != "browser_tabs" || args["op"].as_str() == Some("list"))
                        {
                            return self.done(result);
                        }
                        result
                    }
                    Err(Failure::Cancelled) => return RunOutcome::Cancelled,
                    Err(Failure::Stuck(note)) => return RunOutcome::Stuck { note },
                    Err(Failure::Steer(text)) => {
                        for skipped in std::iter::once(tool_call).chain(calls) {
                            messages.push(ChatMessage::tool(
                                skipped.id,
                                "Not executed: user changed the instruction.",
                            ));
                        }
                        steering = Some(text);
                        continue 'turns;
                    }
                    Err(Failure::Recover(reason)) => {
                        if matches!(
                            crate::control::code(&reason),
                            "partial" | "uncertain" | "unverified" | "timeout"
                        ) {
                            return RunOutcome::Stuck { note: reason };
                        }
                        fallback = true;
                        proof = Evidence::Failed;
                        let lower = reason.to_ascii_lowercase();
                        let mut error = format!(
                            "Action failed: {reason}. Verify any partial effect before continuing."
                        );
                        if let Some(t) = next_target
                            .filter(|_| lower.contains("stale") || lower.contains("invalidated"))
                        {
                            error.push_str("\nFresh observation: ");
                            error.push_str(&self.observe(t).await);
                        }
                        messages.push(ChatMessage::tool(tool_call.id, truncate_for_model(&error)));
                        for skipped in calls {
                            messages.push(ChatMessage::tool(
                                skipped.id,
                                "Skipped because the preceding step failed.",
                            ));
                        }
                        if last_fp.as_deref() == Some(fp.as_str()) {
                            return RunOutcome::Stuck {note: "That action failed twice. Check the target or choose another route.".into()};
                        }
                        last_fp = Some(fp);
                        continue 'turns;
                    }
                };
                if last_fp.as_deref() == Some(fp.as_str()) {
                    repeat_count += 1;
                    if repeat_count >= 2 {
                        stuck_nudges += 1;
                        if stuck_nudges > self.config.max_stuck_nudges {
                            return RunOutcome::Stuck {
                                note: "I couldn't make progress on this step.".into(),
                            };
                        }
                        messages.push(ChatMessage::tool(tool_call.id,format!("{}\nThis action has repeated. Change approach or explain the blocker.",truncate_for_model(&result))));
                        repeat_count = 0;
                        continue;
                    }
                } else {
                    last_fp = Some(fp);
                    repeat_count = 0;
                }

                messages.push(ChatMessage::tool(
                    tool_call.id.clone(),
                    truncate_for_model(&result),
                ));
            }
        }
    }

    /// For reviewed tasks even a fresh observation waits for the revised plan.
    async fn refresh_target(&self, messages: &mut Vec<ChatMessage>, target: Option<Target>) {
        if let Some(target) = target {
            let observation = self.observe(target).await;
            messages.push(ChatMessage::user(format!(
                "[fresh observation]\n{observation}"
            )));
        }
    }

    async fn observe(&self, target: Target) -> String {
        if !self.tools.has("get_window_state") {
            return "(no observation tool available)".to_string();
        }
        let args = json!({ "pid": target.pid, "window_id": target.window_id });
        if self.gate.decide("get_window_state", &args) != Decision::Allow {
            return "(observation not permitted)".into();
        }
        match self.tools.run("get_window_state", args).await {
            Ok(text) => truncate_for_model(&text),
            Err(e) => format!("(observation failed: {})", e.message),
        }
    }
}

fn error_to_outcome(err: crate::error::Error) -> RunOutcome {
    if err.message.contains("usage limit")
        || err
            .fix
            .as_deref()
            .is_some_and(|f| f.contains(MANAGE_USAGE_URL))
    {
        return RunOutcome::Limit {
            reason: err.message,
            manage_usage_url: Some(MANAGE_USAGE_URL.to_string()),
        };
    }
    RunOutcome::Error {
        message: err.message,
    }
}

fn initial_user_message(transcript: &str, context: &WindowContext) -> String {
    format!(
        "{transcript}\n\n[active window at press] {}\n[platform] {}\nThe transcript comes from on-device dictation; treat small wording errors charitably.",
        context.summary(),
        std::env::consts::OS,
    )
}

fn acc_for(list: &mut Vec<ToolCallAcc>, index: usize) -> &mut ToolCallAcc {
    let pos = match list.iter().position(|a| a.index == index) {
        Some(pos) => pos,
        None => {
            list.push(ToolCallAcc {
                index,
                id: String::new(),
                name: String::new(),
                args: String::new(),
            });
            list.len() - 1
        }
    };
    &mut list[pos]
}

fn target_from_args(args: &Value) -> Option<Target> {
    let args = args.get("target").unwrap_or(args);
    let pid = args.get("pid").and_then(|v| v.as_i64())?;
    let window_id = args.get("window_id").and_then(|v| v.as_i64())?;
    Some(Target { pid, window_id })
}

fn cursor_position(
    name: &str,
    args: &Value,
    cua: Option<&crate::integrations::cua::CuaClient>,
) -> Option<(i64, i64)> {
    // move_cursor already takes screen pixels. Browser tools use CSS pixels,
    // which are not a physical location on the desktop.
    match name {
        "move_cursor" => Some((args.get("x")?.as_i64()?, args.get("y")?.as_i64()?)),
        "click" | "right_click" | "double_click" | "scroll" => cua?.screen_point(args),
        _ => None,
    }
}

fn fingerprint(name: &str, args: &Value) -> String {
    format!("{name}|{args}")
}

/// Heuristic screen-change detection from a tool result: an empty result means
/// nothing changed; a `changed`-style boolean anywhere in the JSON is taken at
/// face value. Refine against real Cua result shapes when dogfooding.
pub(crate) fn detect_change(text: &str) -> Option<bool> {
    if text.trim().is_empty() {
        return Some(false);
    }
    let value: Value = serde_json::from_str(text).ok()?;
    find_changed(&value)
}

fn find_changed(value: &Value) -> Option<bool> {
    match value {
        Value::Object(map) => {
            for key in ["changed", "screen_changed", "changed_since_last_read"] {
                if let Some(found) = map.get(key).and_then(|v| v.as_bool()) {
                    return Some(found);
                }
            }
            map.values().find_map(find_changed)
        }
        Value::Array(items) => items.iter().find_map(find_changed),
        _ => None,
    }
}

pub(crate) fn truncate_for_model(text: &str) -> String {
    if text.len() <= MODEL_RESULT_LIMIT {
        return text.to_string();
    }
    let mut cut = MODEL_RESULT_LIMIT;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!(
        "{}\n[... {} chars truncated ...]",
        &text[..cut],
        text.len() - cut
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::model::ToolSpec;
    use crate::agent::tools::LocalTool;
    use futures_util::stream;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    mod plans;

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires two displays and a disposable HastePlacementProbe window on display 2"]
    async fn move_from_desktop_checks_placement_and_preserves_focus() {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let probe = || {
            crate::platform::workspace::windows()
                .into_iter()
                .find(|w| {
                    w.process_name
                        .eq_ignore_ascii_case("HastePlacementProbe.exe")
                })
                .unwrap()
        };
        let before = probe();
        assert_eq!(before.display, 1);
        let foreground = unsafe { GetForegroundWindow() };
        let (_tx, steer) = mpsc::unbounded_channel();
        let (events, _rx) = mpsc::unbounded_channel();
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let result = AgentRun::new(
            None,
            Arc::new(ToolRegistry::empty()),
            Arc::new(crate::safety::DefaultGate::from_settings(
                &Settings::default(),
            )),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "Bring HastePlacementProbe to this monitor".into(),
            WindowContext {
                pointer_display: Some(0),
                ..WindowContext::unknown()
            },
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        )
        .with_artifacts(artifacts.clone())
        .run()
        .await;
        let artifacts = artifacts.lock().unwrap();
        let receipt = artifacts.to_markdown("move", &result.summary_text());
        println!("{receipt}");
        assert!(matches!(result, RunOutcome::Done { .. }));
        assert_eq!(artifacts.report.model_calls, 0);
        assert!(receipt.contains("native_action via win32: 1/1"));
        let after = probe();
        assert_eq!(
            (after.window_id, after.display, after.minimized),
            (before.window_id, 0, false)
        );
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "read-only: requires an unlocked Mac with a battery and display"]
    async fn native_machine_reports_without_a_provider() {
        for (text, expected) in [
            ("What's my uptime on this machine", "Uptime:"),
            ("How much CPU am I using?", "CPU usage:"),
            ("How much RAM am I using?", "RAM:"),
            ("How much disk space is free?", "Startup disk:"),
            ("Check battery charge", "Battery:"),
            ("Am I connected?", "Network:"),
            ("How many displays?", "display"),
            ("What's running on my Mac", "running:"),
        ] {
            let (_tx, steer) = mpsc::unbounded_channel();
            let (events, _rx) = mpsc::unbounded_channel();
            let run = AgentRun::new(
                None,
                Arc::new(ToolRegistry::empty()),
                Arc::new(crate::safety::DefaultGate::new()),
                Arc::new(SilentOverlay),
                RunConfig::default(),
                text.into(),
                WindowContext::unknown(),
                RunChannels {
                    steer,
                    events,
                    cancel: Default::default(),
                },
            );
            let artifacts = run.artifacts.clone();
            let outcome = run.run().await;
            let answer = outcome.summary_text();
            assert!(
                matches!(outcome, RunOutcome::Done { .. }) && answer.contains(expected),
                "{text}: {answer}"
            );
            let artifacts = artifacts.lock().unwrap();
            assert_eq!(artifacts.report.model_calls, 0);
            assert!(
                matches!(artifacts.report.attempts.as_slice(), [a] if a.action == "desktop_report" && a.strategy == "haste" && a.code == "ok")
            );
            eprintln!(
                "Desktop: {}",
                answer
                    .split_once("running:")
                    .map_or(answer.as_str(), |(count, _)| count)
            );
        }
    }

    #[tokio::test]
    async fn blocked_counted_commands_leave_copyable_evidence_without_model_or_dispatch() {
        let (_tx, steer) = mpsc::unbounded_channel();
        let (events, mut rx) = mpsc::unbounded_channel();
        let mut settings = Settings::default();
        settings.excluded_apps.push("brave".into());
        let artifacts = Arc::new(Mutex::new(DevArtifacts::default()));
        let result = AgentRun::new(
            None,
            Arc::new(ToolRegistry::empty()),
            Arc::new(crate::safety::DefaultGate::from_settings(&settings)),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "Start three new tabs in Brave Browser".into(),
            WindowContext::unknown(),
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        )
        .with_artifacts(artifacts.clone())
        .run()
        .await;
        assert!(matches!(result, RunOutcome::Stuck { .. }));
        assert!(matches!(
            rx.recv().await,
            Some(RunEvent::Finished {
                first_action: None,
                ..
            })
        ));
        let artifacts = artifacts.lock().unwrap();
        assert_eq!(artifacts.report.model_calls, 0);
        let text = artifacts.to_markdown("three tabs", &result.summary_text());
        assert!(
            text.contains("browser_tabs via policy: 0/3") && text.contains("blocked"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn invalid_sequences_never_dispatch_a_prefix_or_ask_a_remote_model() {
        for text in [
            "Open Brave and create twenty one tabs",
            "Open Brave and press win+r",
            "Open my project in VS Code",
            "Read my clipboard then open my project in VS Code",
            "isolated browser: close my last tab in Brave",
            "isolated browser: open Spotify and Steam",
            "What's my GPU temperature?",
            "Show me my battery health",
            "Open Safari and check my fan speed",
        ] {
            let (_tx, steer) = mpsc::unbounded_channel();
            let (events, mut rx) = mpsc::unbounded_channel();
            let model = ScriptedModel {
                replies: Mutex::default(),
                default: vec![StreamEvent::Text("NOT DONE: unexpected model call".into())],
            };
            let mut run = AgentRun::new(
                Some(Arc::new(model)),
                Arc::new(ToolRegistry::empty()),
                Arc::new(crate::safety::DefaultGate::new()),
                Arc::new(SilentOverlay),
                RunConfig::default(),
                text.into(),
                WindowContext::unknown(),
                RunChannels {
                    steer,
                    events,
                    cancel: Default::default(),
                },
            );
            run.settings.project_roots.clear();
            let artifacts = run.artifacts.clone();
            assert_eq!(run.model_id(), "Haste Direct", "{text}");
            let result = run.run().await;
            assert!(
                matches!(result, RunOutcome::Error { .. } | RunOutcome::Stuck { .. }),
                "{text}"
            );
            assert!(
                matches!(
                    rx.recv().await,
                    Some(RunEvent::Finished {
                        first_action: None,
                        ..
                    })
                ),
                "{text}"
            );
            assert_eq!(artifacts.lock().unwrap().report.model_calls, 0, "{text}");
        }
    }

    #[tokio::test]
    async fn one_unresolvable_application_prevents_the_whole_launch_group() {
        let (_tx, steer) = mpsc::unbounded_channel();
        let (events, mut rx) = mpsc::unbounded_channel();
        let settings = Settings {
            approval_policy: crate::storage::ApprovalPolicy::Strict,
            ..Default::default()
        };
        let run = AgentRun::new(
            None,
            Arc::new(ToolRegistry::empty()),
            Arc::new(crate::safety::DefaultGate::from_settings(&settings)),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "Open cmd and Brave".into(),
            WindowContext::unknown(),
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        );
        let artifacts = run.artifacts.clone();
        let result = run.run().await;
        assert!(matches!(result, RunOutcome::Stuck { note } if note.contains("cmd")));
        assert!(matches!(
            rx.recv().await,
            Some(RunEvent::Finished {
                first_action: None,
                ..
            })
        ));
        let report = &artifacts.lock().unwrap().report;
        assert_eq!(report.model_calls, 0);
        assert!(report.attempts.iter().all(|attempt| attempt.completed == 0));
    }

    #[tokio::test]
    async fn local_commands_stay_local_even_when_execution_is_unavailable() {
        let mut settings = Settings::default();
        settings.excluded_apps.push("spotify.exe".into());
        for (text, action, reason) in [
            ("Open Haste Settings", "haste_settings", "desktop app"),
            ("Pause Spotify", "media_control", "excluded"),
            ("Split this window left", "arrange_window", "Name the app"),
        ] {
            let (_tx, steer) = mpsc::unbounded_channel();
            let (events, mut rx) = mpsc::unbounded_channel();
            let run = AgentRun::new(
                None,
                Arc::new(ToolRegistry::empty()),
                Arc::new(crate::safety::DefaultGate::from_settings(&settings)),
                Arc::new(SilentOverlay),
                RunConfig::default(),
                text.into(),
                WindowContext::unknown(),
                RunChannels {
                    steer,
                    events,
                    cancel: Default::default(),
                },
            );
            let artifacts = run.artifacts.clone();
            let outcome = run.run().await;
            assert!(
                outcome.summary_text().contains(reason),
                "{text}: {outcome:?}"
            );
            let Some(RunEvent::Finished { steps, .. }) = rx.recv().await else {
                panic!("{text}")
            };
            assert!(steps[0].starts_with("Understood:"));
            let report = &artifacts.lock().unwrap().report;
            assert_eq!(report.model_calls, 0);
            assert_eq!(report.attempts.len(), 1);
            assert_eq!(report.attempts[0].action, action);
            assert_eq!(report.attempts[0].completed, 0);
        }
    }

    #[tokio::test]
    async fn planner_cannot_manufacture_local_media_or_settings_requests() {
        let (_tx, steer) = mpsc::unbounded_channel();
        let (events, _rx) = mpsc::unbounded_channel();
        let mut run = AgentRun::new(
            None,
            Arc::new(ToolRegistry::empty()),
            Arc::new(AllowAll),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "check the console".into(),
            WindowContext::unknown(),
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        );
        for (name, args) in [
            ("media_control", json!({"op":"pause","player":"spotify"})),
            ("haste_settings", json!({"page":"general"})),
            (
                "arrange_window",
                json!({"layout":"left","pid":1,"window_id":2}),
            ),
        ] {
            assert!(matches!(run.dispatch(name, args, false).await,
                Err(Failure::Recover(note)) if note.contains("explicit local command")));
        }
        assert!(run.first_action.is_none());
    }

    #[tokio::test]
    async fn steering_during_direct_approval_does_not_escalate_to_the_model() {
        let (tx, steer) = mpsc::unbounded_channel();
        let (events, mut rx) = mpsc::unbounded_channel();
        let model = ScriptedModel {
            replies: Mutex::default(),
            default: vec![StreamEvent::Text("NOT DONE: unexpected model call".into())],
        };
        let run = AgentRun::new(
            Some(Arc::new(model)),
            Arc::new(ToolRegistry::empty()),
            Arc::new(crate::safety::DefaultGate::new()),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "Close the last two tabs in Brave".into(),
            WindowContext::unknown(),
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        )
        .with_plan_review();
        let artifacts = run.artifacts.clone();
        let task = tokio::spawn(run.run());
        let Some(RunEvent::NeedsApproval { action, respond }) = rx.recv().await else {
            panic!("Closing tabs requires approval")
        };
        assert!(action.contains("last 2 tabs"));
        tx.send(SteerMsg::Steer("never mind".into())).unwrap();
        assert!(matches!(task.await.unwrap(), RunOutcome::Cancelled));
        drop(respond);
        assert_eq!(artifacts.lock().unwrap().report.model_calls, 0);
    }

    struct ScriptedModel {
        replies: Mutex<VecDeque<Vec<StreamEvent>>>,
        default: Vec<StreamEvent>,
    }

    impl ModelClient for ScriptedModel {
        fn model_id(&self) -> &str {
            "scripted"
        }

        fn chat_stream(
            &self,
            _messages: Vec<ChatMessage>,
            _tools: Vec<ToolSpec>,
        ) -> futures_util::future::BoxFuture<
            '_,
            crate::error::Result<crate::agent::model::ChatStream>,
        > {
            Box::pin(async move {
                let events = self
                    .replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| self.default.clone());
                let s = stream::iter(
                    events
                        .into_iter()
                        .map(Ok::<StreamEvent, crate::error::Error>),
                );
                Ok(Box::pin(s) as crate::agent::model::ChatStream)
            })
        }
    }

    struct EchoTool {
        calls: Arc<AtomicUsize>,
    }

    impl LocalTool for EchoTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "echo".to_string(),
                description: "echoes its arguments".to_string(),
                parameters: json!({"type": "object"}),
            }
        }

        fn call(
            &self,
            arguments: Value,
        ) -> futures_util::future::BoxFuture<'_, crate::error::Result<String>> {
            let calls = self.calls.clone();
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(format!("echoed: {arguments}"))
            })
        }
    }

    struct AllowAll;
    impl SafetyGate for AllowAll {
        fn decide(&self, _tool: &str, _args: &Value) -> Decision {
            Decision::Allow
        }
    }

    struct SilentOverlay;
    impl Overlay for SilentOverlay {
        fn set(&self, _state: PillState) {}
        fn cursor_to(&self, _x: i64, _y: i64) {}
    }

    fn tool_call_events() -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                index: 0,
                id: "call_1".to_string(),
                name: "echo".to_string(),
            },
            StreamEvent::ToolCallArgs {
                index: 0,
                delta: "{\"x\":1}".to_string(),
            },
            StreamEvent::Finish("tool_calls".to_string()),
        ]
    }

    async fn drive(
        model: Arc<dyn ModelClient>,
        tools: Arc<ToolRegistry>,
        config: RunConfig,
    ) -> RunOutcome {
        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let run = AgentRun::new(
            Some(model),
            tools,
            Arc::new(AllowAll),
            Arc::new(SilentOverlay),
            config,
            "test task".to_string(),
            WindowContext::unknown(),
            RunChannels {
                steer: steer_rx,
                events: events_tx,
                cancel: CancellationToken::new(),
            },
        );
        let outcome = run.run().await;
        drop(steer_tx);

        let mut finished = false;
        while let Ok(ev) = events_rx.try_recv() {
            if matches!(ev, RunEvent::Finished { .. }) {
                finished = true;
            }
        }
        assert!(finished, "the run must emit a Finished event");
        outcome
    }

    #[tokio::test]
    async fn happy_path_runs_a_tool_then_finishes() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = ToolRegistry::empty();
        registry.add_local(Arc::new(EchoTool {
            calls: calls.clone(),
        }));

        let model = ScriptedModel {
            replies: Mutex::new(VecDeque::from(vec![
                tool_call_events(),
                vec![StreamEvent::Text("DONE: echoed once".to_string())],
            ])),
            default: vec![StreamEvent::Text("DONE: fallback".to_string())],
        };
        let config = RunConfig {
            max_turns: 5,
            done_checks: 0,
            ..RunConfig::default()
        };
        let outcome = drive(Arc::new(model), Arc::new(registry), config).await;
        assert!(matches!(&outcome, RunOutcome::Done { summary, .. } if summary == "echoed once"));
        assert!(matches!(outcome.pill(), PillState::Done { .. }));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    #[ignore = "read-only: requires an unlocked desktop; no external model or driver"]
    async fn native_list_apps_is_discovery_not_a_raw_history_summary() {
        let model = ScriptedModel {
            replies: Mutex::new(VecDeque::from([
                vec![
                    StreamEvent::ToolCallStart {
                        index: 0,
                        id: "lookup".into(),
                        name: "list_apps".into(),
                    },
                    StreamEvent::ToolCallArgs {
                        index: 0,
                        delta: "{}".into(),
                    },
                    StreamEvent::Finish("tool_calls".into()),
                ],
                vec![StreamEvent::Text("DONE: Checked running apps.".into())],
            ])),
            default: vec![StreamEvent::Text("NOT DONE: discovery failed".into())],
        };
        let outcome = drive(
            Arc::new(model),
            Arc::new(ToolRegistry::empty()),
            RunConfig::default(),
        )
        .await;
        let RunOutcome::Done { summary, artifacts } = outcome else {
            panic!("Native discovery did not complete");
        };
        assert!(summary == "Checked running apps.");
        let [attempt] = artifacts.report.attempts.as_slice() else {
            panic!("Expected one native discovery receipt");
        };
        assert_eq!(attempt.action, "list_apps");
        assert_eq!(attempt.code, "ok");
        assert_ne!(attempt.strategy, "cua");
    }

    #[tokio::test]
    async fn turn_limit_stops_the_run() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = ToolRegistry::empty();
        registry.add_local(Arc::new(EchoTool {
            calls: calls.clone(),
        }));

        let model = ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            default: tool_call_events(),
        };
        let config = RunConfig {
            max_turns: 3,
            done_checks: 0,
            ..RunConfig::default()
        };
        let outcome = drive(Arc::new(model), Arc::new(registry), config).await;
        assert!(matches!(outcome, RunOutcome::Limit { .. }));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn pre_cancelled_run_never_calls_the_model() {
        let model = ScriptedModel {
            replies: Mutex::new(VecDeque::new()),
            default: vec![StreamEvent::Text("DONE: should not happen".to_string())],
        };
        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        let (events_tx, _events_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let run = AgentRun::new(
            Some(Arc::new(model)),
            Arc::new(ToolRegistry::empty()),
            Arc::new(AllowAll),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            "test task".to_string(),
            WindowContext::unknown(),
            RunChannels {
                steer: steer_rx,
                events: events_tx,
                cancel,
            },
        );
        let outcome = run.run().await;
        drop(steer_tx);
        assert!(matches!(outcome, RunOutcome::Cancelled));
    }

    #[tokio::test]
    async fn approval_dispatches_once_and_denial_cancel_or_steering_never_dispatch() {
        struct Confirm;
        impl SafetyGate for Confirm {
            fn decide(&self, _: &str, _: &Value) -> Decision {
                Decision::Ask("Publish changes?".into())
            }
        }
        for response in ["approve", "deny", "cancel", "steer"] {
            let model = ScriptedModel {
                replies: Mutex::new(VecDeque::from([tool_call_events()])),
                default: vec![StreamEvent::Text("DONE: published".into())],
            };
            let calls = Arc::new(AtomicUsize::new(0));
            let mut registry = ToolRegistry::empty();
            registry.add_local(Arc::new(EchoTool {
                calls: calls.clone(),
            }));
            let (steer_tx, steer) = mpsc::unbounded_channel();
            let (events, mut rx) = mpsc::unbounded_channel();
            let cancel = CancellationToken::new();
            let run = AgentRun::new(
                Some(Arc::new(model)),
                Arc::new(registry),
                Arc::new(Confirm),
                Arc::new(SilentOverlay),
                RunConfig::default(),
                "publish changes".into(),
                WindowContext::unknown(),
                RunChannels {
                    steer,
                    events,
                    cancel: cancel.clone(),
                },
            );
            let task = tokio::spawn(run.run());
            let Some(RunEvent::NeedsApproval { respond, .. }) = rx.recv().await else {
                panic!()
            };
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            match response {
                "cancel" => cancel.cancel(),
                "steer" => steer_tx
                    .send(SteerMsg::Steer("just look instead".into()))
                    .unwrap(),
                _ => respond.send(response == "approve").unwrap(),
            }
            let result = task.await.unwrap();
            let Some(RunEvent::Finished {
                first_action,
                steps,
                ..
            }) = rx.recv().await
            else {
                panic!()
            };
            assert_eq!(
                matches!(result, RunOutcome::Done { .. }),
                response == "approve"
            );
            assert_eq!(first_action.is_some(), response == "approve");
            assert_eq!(
                calls.load(Ordering::SeqCst),
                usize::from(response == "approve")
            );
            if response == "deny" {
                assert_eq!(steps, ["Denied: echo"]);
            }
        }
    }

    #[tokio::test]
    async fn a_blocker_or_chitchat_cannot_become_success() {
        for reply in [
            "NOT DONE: Sign in to continue",
            "I'm listening. What would you like me to do?",
            "NOT DONE: Which repository?",
            "It looks fine.",
            "DONE: Opened it",
            "DONE: Opened it?",
        ] {
            let model = ScriptedModel {
                replies: Mutex::new(VecDeque::from([vec![StreamEvent::Text(reply.into())]])),
                default: vec![StreamEvent::Text("DONE: fallback".into())],
            };
            let outcome = drive(
                Arc::new(model),
                Arc::new(ToolRegistry::empty()),
                RunConfig::default(),
            )
            .await;
            let asked = reply.ends_with('?') && !reply.starts_with("DONE");
            assert_eq!(
                outcome.status_label(),
                if asked { "question" } else { "stuck" },
                "{reply}"
            );
            if let Some(note) = reply.strip_prefix("NOT DONE: ") {
                assert_eq!(outcome.summary_text(), note);
            }
        }
    }

    #[test]
    fn a_click_needs_evidence_on_the_same_surface() {
        let mut proof = Evidence::None;
        let target = json!({"pid":123,"window_id":4});
        proof.record("click", &target, "ok");
        proof.record("get_window_state", &json!({"pid":123,"window_id":7}), "ok");
        assert_ne!(proof, Evidence::Observed);
        proof.record("get_window_state", &target, "checked");
        assert_eq!(proof, Evidence::Observed);
        proof.record("cdp_click", &json!({}), "ok");
        proof.record("list_windows", &json!({}), "ok");
        assert_ne!(proof, Evidence::Observed);
        proof.record("cdp_snapshot", &json!({}), "checkout");
        assert_eq!(proof, Evidence::Observed);
    }

    #[test]
    fn change_detection_reads_booleans_and_emptiness() {
        assert_eq!(detect_change(""), Some(false));
        assert_eq!(detect_change("   "), Some(false));
        assert_eq!(detect_change("{\"changed\": true}"), Some(true));
        assert_eq!(
            detect_change("{\"observation\": {\"changed\": false}}"),
            Some(false)
        );
        assert_eq!(detect_change("plain text result"), None);
    }

    #[test]
    fn model_results_truncate_on_char_boundaries() {
        let long = "x".repeat(MODEL_RESULT_LIMIT + 10);
        let out = truncate_for_model(&long);
        assert!(out.contains("truncated"));
        assert!(out.len() < long.len() + 100);
        assert_eq!(truncate_for_model("short"), "short");
    }

    #[test]
    fn cursor_and_target_parse_from_args() {
        let point = json!({"x": -50, "y": 6});
        assert_eq!(cursor_position("move_cursor", &point, None), Some((-50, 6)));
        assert_eq!(cursor_position("cdp_click", &point, None), None);
        assert_eq!(cursor_position("click", &point, None), None);
        assert!(target_from_args(&json!({"pid": 1, "window_id": 2})).is_some());
        assert!(target_from_args(&json!({"pid": 1})).is_none());
    }
}
