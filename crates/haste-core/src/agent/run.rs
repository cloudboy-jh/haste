//! The agent run loop: one task, from transcript to dev artifacts.
//!
//! - tools execute as soon as they finish streaming (a new tool-call index or
//!   the end of the stream marks the previous call complete);
//! - every call passes the safety gate before it runs;
//! - steering cancels the in-flight model call, takes a fresh observation and
//!   replans; the kill hotkey cancels outright;
//! - turn, wall-time and output-token limits stop the run cleanly;
//! - repeated identical actions nudge the model, then stop the task as stuck;
//! - a done check re-observes the target before "done" is accepted;
//! - cleanup always runs, releasing whatever Cua Driver held.

use crate::agent::gate::{Decision, SafetyGate};
use crate::agent::model::{ChatMessage, ModelClient, StreamEvent, ToolCall};
use crate::agent::prompt::DEV_TASK_PROMPT;
use crate::agent::tools::ToolRegistry;
use crate::auth::chatgpt::MANAGE_USAGE_URL;
use crate::context::WindowContext;
use crate::overlay::{Overlay, PillState};
use crate::storage::DevArtifacts;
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
    NeedsApproval {
        action: String,
        respond: oneshot::Sender<bool>,
    },
    Finished(RunOutcome),
}

#[derive(Debug, Clone)]
pub enum RunOutcome {
    Done {
        summary: String,
        steps: Vec<String>,
        artifacts: DevArtifacts,
    },
    Cancelled,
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
            RunOutcome::Stuck { .. } => "stuck",
            RunOutcome::Limit { .. } => "limit",
            RunOutcome::Error { .. } => "error",
        }
    }

    pub fn summary_text(&self) -> String {
        match self {
            RunOutcome::Done { summary, .. } => summary.clone(),
            RunOutcome::Cancelled => "cancelled".to_string(),
            RunOutcome::Stuck { note } => note.clone(),
            RunOutcome::Limit { reason, .. } => reason.clone(),
            RunOutcome::Error { message } => message.clone(),
        }
    }

    fn pill(&self) -> PillState {
        match self {
            RunOutcome::Done {
                summary, artifacts, ..
            } => PillState::Done {
                summary: summary.clone(),
                artifacts: artifacts.clone(),
            },
            RunOutcome::Cancelled => PillState::Cancelled,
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
    model: Arc<dyn ModelClient>,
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

#[derive(Debug, Clone, Copy)]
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
        model: Arc<dyn ModelClient>,
        tools: Arc<ToolRegistry>,
        gate: Arc<dyn SafetyGate>,
        overlay: Arc<dyn Overlay>,
        config: RunConfig,
        transcript: String,
        context: WindowContext,
        channels: RunChannels,
    ) -> Self {
        Self {
            model,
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

    pub fn with_artifacts(mut self, artifacts: Arc<Mutex<DevArtifacts>>) -> Self {
        self.artifacts = artifacts;
        self
    }
    /// Run one task to an outcome, always cleaning up first.
    pub async fn run(mut self) -> RunOutcome {
        let outcome = self.run_loop().await;
        self.tools.cleanup().await;
        self.overlay.set(outcome.pill());
        let _ = self.events.send(RunEvent::Finished(outcome.clone()));
        outcome
    }

    async fn run_loop(&mut self) -> RunOutcome {
        let mut messages = vec![
            ChatMessage::system(DEV_TASK_PROMPT),
            ChatMessage::user(initial_user_message(&self.transcript, &self.context)),
        ];
        let tools = self.tools.specs();
        let started = Instant::now();
        let mut turns: u32 = 0;
        let mut output_tokens: u64 = 0;
        let mut last_fp: Option<String> = None;
        let mut repeat_count: u32 = 0;
        let mut stuck_nudges: u32 = 0;
        let mut done_checks: u32 = 0;
        let mut changed_nudged = false;
        let mut last_change: Option<bool> = None;
        let mut target: Option<Target> = None;
        let mut any_tool = false;
        let mut steps: Vec<String> = Vec::new();

        'turns: loop {
            if self.cancel.is_cancelled() {
                return RunOutcome::Cancelled;
            }
            if turns >= self.config.max_turns {
                return RunOutcome::Limit {
                    reason: format!("turn limit reached ({} turns)", self.config.max_turns),
                    manage_usage_url: None,
                };
            }
            if started.elapsed() >= self.config.max_wall {
                return RunOutcome::Limit {
                    reason: format!("time limit reached ({} s)", self.config.max_wall.as_secs()),
                    manage_usage_url: None,
                };
            }
            turns += 1;
            self.overlay.set(PillState::Thinking);
            // Wait for the model stream; steering or kill can preempt it.
            let stream = loop {
                tokio::select! {
                    _ = self.cancel.cancelled() => return RunOutcome::Cancelled,
                    msg = self.steer.recv() => match msg {
                        None | Some(SteerMsg::Cancel) => return RunOutcome::Cancelled,
                        Some(SteerMsg::Steer(text)) => {
                            self.apply_steer(&mut messages, target, text).await;
                            continue 'turns;
                        }
                    },
                    result = self.model.chat_stream(messages.clone(), tools.clone()) => break result,
                }
            };
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(e) => return error_to_outcome(e),
            };
            let mut text = String::new();
            let mut accs: Vec<ToolCallAcc> = Vec::new();
            let mut steer_pending: Option<String> = None;
            loop {
                tokio::select! {
                    _ = self.cancel.cancelled() => return RunOutcome::Cancelled,
                    msg = self.steer.recv() => match msg {
                        None | Some(SteerMsg::Cancel) => return RunOutcome::Cancelled,
                        Some(SteerMsg::Steer(text)) => {
                            steer_pending = Some(text);
                            break;
                        }
                    },
                    event = stream.next() => match event {
                        None => break,
                        Some(Err(e)) => return error_to_outcome(e),
                        Some(Ok(StreamEvent::Text(t))) => text.push_str(&t),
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
                        Some(Ok(StreamEvent::Finish(_))) => {}
                        Some(Ok(StreamEvent::Usage { output_tokens: n })) => output_tokens += n,
                    },
                }
            }
            // Dropping the stream here cancels the in-flight model call.
            if let Some(text) = steer_pending {
                self.apply_steer(&mut messages, target, text).await;
                continue 'turns;
            }

            if output_tokens > self.config.max_output_tokens {
                return RunOutcome::Limit {
                    reason: format!("output token cap reached (~{output_tokens} tokens)"),
                    manage_usage_url: None,
                };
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

                if claim.starts_with("NOT DONE") {
                    messages.push(ChatMessage::user(
                        "You replied NOT DONE without taking an action. Continue with tools, or state the exact blocker.",
                    ));
                    continue;
                }

                if last_change == Some(false) && !changed_nudged {
                    changed_nudged = true;
                    messages.push(ChatMessage::user(
                        "Your last action changed nothing on screen. Re-observe the target and either act differently or explain why the task is complete.",
                    ));
                    continue;
                }

                if self.config.done_checks > 0
                    && done_checks < self.config.done_checks
                    && any_tool
                    && target.is_some()
                {
                    done_checks += 1;
                    let observation = self.observe(target.unwrap()).await;
                    messages.push(ChatMessage::user(format!(
                        "[done check {done_checks}/{}] Fresh observation of the current target:\n{observation}\n\nIf the original request is complete, reply exactly `DONE: <one-line result with artifacts>`. Otherwise reply `NOT DONE: <what is missing>` and take the next action with tools.",
                        self.config.done_checks
                    )));
                    continue;
                }

                let summary = claim
                    .strip_prefix("DONE:")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| claim.trim().to_string());
                let artifacts = self.artifacts.lock().unwrap().clone();
                return RunOutcome::Done {
                    summary,
                    steps,
                    artifacts,
                };
            }

            for tool_call in tool_calls {
                let name = tool_call.function.name.clone();
                let args: Value = match serde_json::from_str(&tool_call.function.arguments) {
                    Ok(value @ Value::Object(_)) => value,
                    _ => {
                        messages.push(ChatMessage::tool(
                            tool_call.id.clone(),
                            format!("error: `{name}` arguments were not a JSON object"),
                        ));
                        continue;
                    }
                };

                match self.gate.decide(&name, &args) {
                    Decision::Allow => {}
                    Decision::Deny(reason) => {
                        messages.push(ChatMessage::tool(
                            tool_call.id.clone(),
                            format!("denied: {reason}"),
                        ));
                        continue;
                    }
                    Decision::Ask(action) => {
                        self.overlay
                            .set(PillState::NeedsApproval { action: action.clone() });
                        let (respond_tx, respond_rx) = oneshot::channel();
                        if self
                            .events
                            .send(RunEvent::NeedsApproval {
                                action,
                                respond: respond_tx,
                            })
                            .is_err()
                        {
                            return RunOutcome::Cancelled;
                        }
                        let approved = tokio::select! {
                            _ = self.cancel.cancelled() => return RunOutcome::Cancelled,
                            decision = respond_rx => decision.unwrap_or(false),
                        };
                        if !approved {
                            messages.push(ChatMessage::tool(
                                tool_call.id.clone(),
                                "the user denied this action; do not retry it without a new instruction",
                            ));
                            continue;
                        }
                    }
                }

                self.overlay.set(PillState::ToolRunning { tool: name.clone() });
                if let Some((x, y)) = cursor_position(&args) {
                    self.overlay.cursor_to(x, y);
                }

                let result = match self.tools.run(&name, args.clone()).await {
                    Ok(text) => text,
                    Err(e) => format!("error: {}", e.message),
                };
                any_tool = true;
                steps.push(name.clone());
                if let Some(changed) = detect_change(&result) {
                    last_change = Some(changed);
                }
                if let Some(t) = target_from_args(&args) {
                    target = Some(t);
                }

                let fp = fingerprint(&name, &args);
                if last_fp.as_deref() == Some(fp.as_str()) {
                    repeat_count += 1;
                    if repeat_count >= 2 {
                        stuck_nudges += 1;
                        if stuck_nudges > self.config.max_stuck_nudges {
                            return RunOutcome::Stuck {
                                note: format!(
                                    "`{name}` repeated {} times with no progress",
                                    repeat_count + 1
                                ),
                            };
                        }
                        messages.push(ChatMessage::user(format!(
                            "You are repeating `{name}` with identical arguments and no progress. Take a different approach or explain the blocker."
                        )));
                        repeat_count = 0;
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

    /// Steering cancels the in-flight call, takes a fresh observation of the
    /// tracked target, and replans with the new instruction.
    async fn apply_steer(&mut self, messages: &mut Vec<ChatMessage>, target: Option<Target>, text: String) {
        messages.push(ChatMessage::user(format!("[steering] {text}")));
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
    let pid = args.get("pid").and_then(|v| v.as_i64())?;
    let window_id = args.get("window_id").and_then(|v| v.as_i64())?;
    Some(Target { pid, window_id })
}

fn cursor_position(args: &Value) -> Option<(i64, i64)> {
    let x = args.get("x").and_then(|v| v.as_i64())?;
    let y = args.get("y").and_then(|v| v.as_i64())?;
    Some((x, y))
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
        ) -> futures_util::future::BoxFuture<'_, crate::error::Result<crate::agent::model::ChatStream>>
        {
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

    async fn drive(model: Arc<dyn ModelClient>, tools: Arc<ToolRegistry>, config: RunConfig) -> RunOutcome {
        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        let (events_tx, mut events_rx) = mpsc::unbounded_channel();
        let run = AgentRun::new(
            model,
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
            if matches!(ev, RunEvent::Finished(_)) {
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
            Arc::new(model),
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
        assert_eq!(cursor_position(&json!({"x": 5, "y": 6})), Some((5, 6)));
        assert_eq!(cursor_position(&json!({"element_token": "s1:2"})), None);
        assert!(target_from_args(&json!({"pid": 1, "window_id": 2})).is_some());
        assert!(target_from_args(&json!({"pid": 1})).is_none());
    }
}
