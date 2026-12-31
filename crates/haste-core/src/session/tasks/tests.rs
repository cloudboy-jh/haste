use super::*;
use crate::safety::DefaultGate;
use crate::voice::LocalVoiceEngine;
use SessionCommand::*;

struct Worker {
    events: mpsc::UnboundedSender<RunEvent>,
    steer: mpsc::UnboundedReceiver<SteerMsg>,
    paused: watch::Receiver<bool>,
    cancel: CancellationToken,
}

fn attach(tasks: &mut Tasks, transcript: &str) -> Worker {
    let (events, rx) = mpsc::unbounded_channel();
    let (tx, steer) = mpsc::unbounded_channel();
    let (pause, paused) = watch::channel(false);
    let cancel = CancellationToken::new();
    tasks.serial += 1;
    let id = tasks.serial;
    tasks.live.push(Task {
        run: id,
        #[cfg(any(windows, target_os = "macos"))]
        receipt: crate::daemon::Request::borrowed(None),
        id,
        transcript: (!mentions_clipboard(transcript)).then(|| transcript.into()),
        target_window: format!("{transcript} window"),
        model: "Local command".into(),
        started_at: Instant::now(),
        request: Request::new(Instant::now(), Source::Desktop),
        artifacts: Arc::new(Mutex::new(DevArtifacts::default())),
        steer: tx,
        #[cfg(target_os = "macos")]
        accepts_drafts: true,
        pause,
        cancel: cancel.clone(),
        events: rx,
        approval: None,
        #[cfg(target_os = "macos")]
        phone: None,
        #[cfg(target_os = "macos")]
        chat: false,
        state: PillState::Thinking,
    });
    tasks.selected = Some(id);
    Worker {
        events,
        steer,
        paused,
        cancel,
    }
}

fn prompt(tasks: &mut Tasks, run: u64, action: &str) -> (u64, oneshot::Receiver<bool>) {
    let (respond, decision) = oneshot::channel();
    tasks.ask(run, action.into(), respond, false);
    let id = tasks.live.iter().find(|t| t.run == run).unwrap().id;
    (id, decision)
}

#[cfg(target_os = "macos")]
mod iphone {
    use super::*;

    struct Client {
        cancel: CancellationToken,
        approval: watch::Receiver<bool>,
        result: oneshot::Receiver<Result<String, String>>,
    }

    fn request(text: &str) -> (RemoteTask, Client) {
        let (approval, pending) = watch::channel(false);
        let (result, reply) = oneshot::channel();
        let cancel = CancellationToken::new();
        (
            RemoteTask {
                text: text.into(),
                activity: None,
                review_plans: false,
                cancel: cancel.clone(),
                approval,
                result,
            },
            Client {
                cancel,
                approval: pending,
                result: reply,
            },
        )
    }

    fn desktop() -> (Session, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
        let session = session(Arc::new(Display::default()), HistoryStore::at(&path));
        (session, path)
    }

    async fn next(s: &mut Session) -> Option<PillState> {
        let (run, event) = tokio::time::timeout(Duration::from_secs(3), s.tasks.next(&s.deps))
            .await
            .unwrap();
        s.tasks.event(run, event, &s.deps)
    }

    #[test]
    fn both_microphones_give_the_same_local_responses() {
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        let mut phone = PhoneConversation::default();
        for spoken in [
            "Hello.",
            "Can you hear me?",
            "Who are you?",
            "What can you do?",
        ] {
            assert!(s.route_speech(spoken.into(), desktop_request()).is_none());
            let intent = phone.classify(spoken, &s.deps.model);
            let states = overlay.states.lock().unwrap();
            match (states.last(), intent) {
                (Some(PillState::Reply { text }), PhoneIntent::Reply(reply)) => {
                    assert_eq!(text, &reply)
                }
                (Some(PillState::Discover), PhoneIntent::Discover) => {}
                other => panic!("different responses to {spoken}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn a_phone_cannot_answer_an_armed_prompt_or_bypass_the_task_limit() {
        let (mut s, path) = desktop();
        let worker = attach(&mut s.tasks, "local");
        let (id, mut decision) = prompt(&mut s.tasks, 1, "Publish?");
        s.command(SteerTask(id));
        s.deps.settings.write().unwrap().max_tasks = 2;
        let (task, client) = request("yes");
        s.command(Remote(task));
        assert!(*client.approval.borrow());
        assert!(s.tasks.views()[0].selected);
        assert_eq!(
            s.tasks.take_reply(),
            Some(Reply {
                id,
                answering: true,
            })
        );
        assert!(matches!(
            decision.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let (extra, rejected) = request("stop");
        s.command(Remote(extra));
        assert!(rejected.result.await.unwrap().is_err());
        assert!(!*rejected.approval.borrow());
        client.cancel.cancel();
        assert!(next(&mut s).await.is_none());
        assert!(client.result.await.unwrap().is_err());
        assert!(!*client.approval.borrow());
        assert!(!worker.cancel.is_cancelled());
        s.command(Decide(id, true));
        assert_eq!(decision.await, Ok(true));
        let history = s.deps.history.list();
        std::fs::remove_file(path).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].status, "cancelled");
        assert!(history[0].model.is_empty() && history[0].target_window.is_empty());
    }

    #[tokio::test]
    async fn desktop_chat_does_not_send_private_questions_to_the_provider() {
        let (mut s, _) = desktop();
        s.deps.settings.write().unwrap().browser_access = false;
        for phrase in [
            "Ask Grok what’s happening today?",
            "Ask ChatGPT about this code",
            "Send that",
            "Clear the message",
            "Read me the response",
        ] {
            s.start(
                phrase.into(),
                WindowContext::unknown(),
                Instant::now(),
                None,
            );
            assert!(!s.answers.busy());
            assert!(
                matches!(next(&mut s).await, Some(PillState::Error { message })
                    if message.contains("Settings → Devices → Browser") && !message.contains(phrase)),
                "{phrase}"
            );
        }
        assert!(s.deps.history.list().is_empty());
    }

    #[tokio::test]
    async fn disconnected_chat_never_uses_a_planner_or_records_the_prompt() {
        let (mut s, _) = desktop();
        s.deps.settings.write().unwrap().browser_access = false;
        let (request, client) = request("Ask Grok about my private code");
        s.tasks.remote(&s.deps, &s.updates, request, |_| {
            panic!("unexpected capture")
        });
        assert!(!s.tasks.views()[0].title.contains("private code"));
        assert!(matches!(next(&mut s).await, Some(PillState::Error { .. })));
        let error = client.result.await.unwrap().unwrap_err();
        assert!(error.contains("Settings → Devices → Browser"));
        assert!(!error.contains("private code"));
        assert!(s.deps.history.list().is_empty());
    }

    #[tokio::test]
    async fn a_named_close_asks_once_for_the_specific_action_without_desktop_context() {
        let (mut s, path) = desktop();
        let text = "Close the last two tabs in Brave";
        let (request, client) = request(text);
        s.tasks.remote(&s.deps, &s.updates, request, |_| {
            panic!("unexpected context capture")
        });
        let original = s.tasks.views()[0].id;
        assert!(next(&mut s).await.is_none());
        let tool = s.tasks.views().pop().unwrap();
        assert_ne!(original, tool.id);
        let prompt = tool.approval.unwrap();
        assert!(prompt.contains("iPhone") && prompt.contains("last 2 tabs"));
        s.command(Decide(original, true));
        assert!(*client.approval.borrow());
        client.cancel.cancel();
        assert!(matches!(next(&mut s).await, Some(PillState::Cancelled)));
        assert!(!*client.approval.borrow());
        assert!(client.result.await.unwrap().is_err());
        let history = s.deps.history.list();
        std::fs::remove_file(path).unwrap();
        assert_eq!(history[0].model, "Haste Direct");
        assert!(history[0].first_action_ms.is_none());
    }

    #[test]
    fn only_a_single_explicit_destructive_request_can_skip_the_general_prompt() {
        use super::remote_task::confirmation_only;
        for text in [
            "Close Spotify",
            "Quit Spotify",
            "Close the last two tabs in Brave",
        ] {
            assert!(confirmation_only(text).is_some(), "{text}");
        }
        for text in [
            "Close this window",
            "Close Spotify then open Notes",
            "Open Spotify",
            "Read my clipboard",
            "Publish changes",
        ] {
            assert!(confirmation_only(text).is_none(), "{text}");
        }
    }

    #[tokio::test]
    async fn revocation_interrupts_an_active_planner_without_stopping_the_mac_task() {
        use crate::agent::model::{ChatMessage, ChatStream, ToolSpec};
        use futures_util::future::BoxFuture;
        use tokio::sync::Notify;

        #[derive(Default)]
        struct Waiting(Notify);
        impl ModelClient for Waiting {
            fn model_id(&self) -> &str {
                "waiting"
            }

            fn chat_stream(
                &self,
                messages: Vec<ChatMessage>,
                tools: Vec<ToolSpec>,
            ) -> BoxFuture<'_, Result<ChatStream>> {
                assert!(tools.is_empty());
                assert!(messages[1]
                    .content
                    .as_deref()
                    .unwrap()
                    .contains("publish changes"));
                self.0.notify_one();
                Box::pin(std::future::pending())
            }
        }

        let (mut s, path) = desktop();
        let worker = attach(&mut s.tasks, "local");
        let model = Arc::new(Waiting::default());
        *s.deps.model.write().unwrap() = Some(model.clone());
        let (task, client) = request("publish changes");
        s.tasks
            .remote(&s.deps, &s.updates, task, |_| Ok(WindowContext::unknown()));
        let id = s.tasks.views()[1].id;
        s.command(Decide(id, true));
        let event = tokio::time::timeout(Duration::from_secs(3), async {
            let (event, _) = tokio::join!(s.tasks.next(&s.deps), async {
                model.0.notified().await;
                client.cancel.cancel();
            });
            event
        })
        .await
        .unwrap();
        let (run, event) = event;
        assert!(matches!(
            event,
            RunEvent::Finished {
                outcome: RunOutcome::Cancelled,
                ..
            }
        ));
        s.tasks.event(run, event, &s.deps);
        assert!(client.result.await.unwrap().is_err());
        assert!(!worker.cancel.is_cancelled());
        let history = s.deps.history.list();
        std::fs::remove_file(path).unwrap();
        assert_eq!(history[0].model, "waiting");
        assert_eq!(history[0].status, "cancelled");
    }

    #[tokio::test]
    async fn denial_skips_context_and_approval_checks_current_exclusions_before_planning() {
        let (mut s, path) = desktop();
        for yes in [false, true] {
            let (task, client) = request("Review the report");
            s.tasks.remote(&s.deps, &s.updates, task, |excluded| {
                assert!(excluded.iter().any(|a| a == "private-app"));
                Err(Error::new("secret window name"))
            });
            let id = s.tasks.views()[0].id;
            if yes {
                s.deps.settings.write().unwrap().excluded_apps = vec!["private-app".into()];
            }
            s.command(Decide(id, yes));
            let terminal = next(&mut s).await;
            if yes {
                assert!(matches!(
                    terminal,
                    Some(PillState::Error { message }) if message.contains("allowed app")
                ));
            } else {
                assert!(matches!(terminal, Some(PillState::Cancelled)));
            }
            assert!(!client.result.await.unwrap().unwrap_err().contains("secret"));
            assert!(!*client.approval.borrow());
        }
        let history = s.deps.history.list();
        std::fs::remove_file(path).unwrap();
        assert!(history
            .iter()
            .all(|entry| entry.model.is_empty() && entry.target_window.is_empty()));
    }

    #[tokio::test]
    async fn completion_never_forwards_clipboard_model_output_or_partial_failure_details() {
        for text in ["Read my clipboard", "Review the report"] {
            for success in [false, true] {
                let (mut s, path) = desktop();
                let (task, client) = request(text);
                s.command(Remote(task));
                let run = s.tasks.live[0].run;
                let outcome = if success {
                    RunOutcome::Done {
                        summary: "private desktop text".into(),
                        artifacts: DevArtifacts::default(),
                    }
                } else {
                    RunOutcome::Error {
                        message: "secret file path".into(),
                    }
                };
                s.tasks.event(
                    run,
                    RunEvent::Finished {
                        outcome,
                        steps: vec!["private step".into()],
                        first_action: Some(Instant::now()),
                    },
                    &s.deps,
                );
                std::fs::remove_file(path).unwrap();
                if success {
                    assert_eq!(
                        client.result.await.unwrap().unwrap(),
                        "Completed on your Mac."
                    );
                } else {
                    assert!(client.result.await.is_err());
                }
                assert!(!*client.approval.borrow());
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn activity_decisions_are_single_use_and_stopping_targets_only_the_reviewed_task() {
    let mut tasks = Tasks::default();
    let first = attach(&mut tasks, "first");
    let second = attach(&mut tasks, "second");
    let (id, mut decision) = prompt(&mut tasks, 1, "Plan: Check the layout.");
    let act = |tasks: &mut Tasks, id, decision: Option<bool>| {
        let (reply, mut rx) = oneshot::channel();
        tasks.act(live::Control {
            id,
            decision: decision.map(usize::from),
            reply,
        });
        rx.try_recv().unwrap()
    };
    assert!(!act(&mut tasks, id, None));
    assert!(act(&mut tasks, id, Some(true)));
    assert_eq!(decision.try_recv(), Ok(true));
    assert!(!act(&mut tasks, id, Some(true)));
    let (next, mut repeated) = prompt(&mut tasks, 1, "Plan: Check the layout.");
    assert!(!act(&mut tasks, id, Some(true)));
    assert!(act(&mut tasks, next, Some(false)));
    assert_eq!(repeated.try_recv(), Ok(false));
    assert!(act(&mut tasks, next, None));
    assert!(first.cancel.is_cancelled());
    assert!(!second.cancel.is_cancelled());
}

#[test]
fn folder_selection_rejects_binary_approval_and_stale_buttons() {
    let mut tasks = Tasks::default();
    let _worker = attach(&mut tasks, "Install Blender");
    let ask = |tasks: &mut Tasks| {
        let (tx, rx) = oneshot::channel();
        tasks.request(
            1,
            "Download to".into(),
            Response::Choice(
                vec!["Cancel".into(), "Downloads".into(), "Applications".into()],
                tx,
            ),
            true,
        );
        (tasks.views()[0].id, rx)
    };
    let (id, mut first) = ask(&mut tasks);
    tasks.command(Decide(id, true));
    tasks.command(Choose(id, 3));
    assert_eq!(first.try_recv(), Err(oneshot::error::TryRecvError::Empty));
    tasks.command(Choose(id, 2));
    assert_eq!(first.try_recv(), Ok(2));
    let (next, mut second) = ask(&mut tasks);
    tasks.command(Choose(id, 1));
    assert_eq!(second.try_recv(), Err(oneshot::error::TryRecvError::Empty));
    tasks.command(StopTask(next));
    assert_eq!(second.try_recv(), Err(oneshot::error::TryRecvError::Closed));
}

#[test]
fn simultaneous_approvals_are_isolated_and_stale_clicks_do_not_authorize_a_repeat() {
    let mut tasks = Tasks::default();
    let _first = attach(&mut tasks, "first");
    let _second = attach(&mut tasks, "second");
    let (a, mut answer_a) = prompt(&mut tasks, 1, "Send message?");
    let (b, mut answer_b) = prompt(&mut tasks, 2, "Send message?");
    tasks.command(Select(a));
    tasks.command(Approve(true));
    assert!(matches!(
        answer_a.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    tasks.command(Decide(b, false));
    assert_eq!(answer_b.try_recv(), Ok(false));
    let views = tasks.views();
    assert!(views[0].selected && views[0].approval.is_some());
    assert!(!views[1].selected && views[1].approval.is_none());
    tasks.command(SteerTask(a));
    let reply = tasks.take_reply().unwrap();
    tasks.command(Decide(a, true));
    assert_eq!(answer_a.try_recv(), Ok(true));
    let (new_id, mut repeated) = prompt(&mut tasks, 1, "Send message?");
    tasks.remove(2);
    tasks.command(Approve(true));
    tasks.command(Decide(a, true));
    assert!(tasks.direct(reply, "yes".into()).is_err());
    assert!(matches!(
        repeated.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    tasks.command(Decide(new_id, false));
    assert_eq!(repeated.try_recv(), Ok(false));
}

#[test]
fn changing_selection_mid_sentence_never_redirects_steering_or_voice_approval() {
    let mut tasks = Tasks::default();
    let mut first = attach(&mut tasks, "first");
    let mut second = attach(&mut tasks, "second");
    let (a, mut answer_a) = prompt(&mut tasks, 1, "Submit?");
    let (b, mut answer_b) = prompt(&mut tasks, 2, "Delete?");
    tasks.command(SteerTask(a));
    let reply = tasks.take_reply().unwrap();
    tasks.command(Select(b));
    tasks.direct(reply, "yes".into()).unwrap();
    assert_eq!(answer_a.try_recv(), Ok(true));
    assert!(matches!(
        answer_b.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    tasks.command(SteerTask(b));
    let reply = tasks.take_reply().unwrap();
    tasks.command(Select(a));
    tasks
        .direct(reply, "check the archive instead".into())
        .unwrap();
    assert!(
        matches!(second.steer.try_recv(), Ok(SteerMsg::Steer(s)) if s == "check the archive instead")
    );
    assert!(matches!(
        answer_b.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    assert!(first.steer.try_recv().is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn reviewed_follow_up_never_retargets_approves_or_stops() {
    let mut tasks = Tasks::default();
    let mut first = attach(&mut tasks, "first");
    let mut second = attach(&mut tasks, "second");
    tasks.follow_up(1, "check the patch".into()).unwrap();
    assert!(matches!(first.steer.try_recv(), Ok(SteerMsg::Steer(s)) if s == "check the patch"));
    assert!(second.steer.try_recv().is_err());
    assert!(tasks.follow_up(1, "Never mind!".into()).is_err());
    assert!(!first.cancel.is_cancelled());
    let (id, mut answer) = prompt(&mut tasks, 1, "Publish?");
    assert!(tasks.follow_up(1, "approve".into()).is_err());
    assert!(tasks.follow_up(id, "yes".into()).is_err());
    assert!(matches!(
        answer.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert!(first.steer.try_recv().is_err());
    tasks.command(StopTask(2));
    assert!(tasks.follow_up(2, "try again".into()).is_err());
    assert!(second.steer.try_recv().is_err());
}

#[test]
fn task_end_preserves_other_selection_and_falls_back_to_a_waiting_approval() {
    let mut tasks = Tasks::default();
    let _one = attach(&mut tasks, "one");
    let _two = attach(&mut tasks, "two");
    let _three = attach(&mut tasks, "three");
    let _four = attach(&mut tasks, "four");
    let (id, _answer) = prompt(&mut tasks, 1, "Upload?");
    tasks.command(SteerTask(2));
    let reply = tasks.take_reply().unwrap();
    tasks.remove(3);
    assert_eq!(tasks.selected, Some(2));
    tasks.remove(2);
    assert!(tasks.direct(reply, "continue".into()).is_err());
    tasks.command(Select(2));
    assert_eq!(tasks.views().iter().find(|t| t.selected).unwrap().id, id);
    assert!(
        matches!(tasks.pill(&Settings::default()), Some(PillState::NeedsApproval { action }) if action == "Upload?")
    );
}

#[test]
fn pause_and_stop_are_individual_but_kill_denies_all_waiting_approvals() {
    let mut tasks = Tasks::default();
    let first = attach(&mut tasks, "one");
    let second = attach(&mut tasks, "two");
    let third = attach(&mut tasks, "three");
    let settings = Settings {
        max_tasks: 3,
        ..Settings::default()
    };
    assert!(!tasks.has_room(&settings));
    tasks.command(Pause(1, true));
    assert!(*first.paused.borrow());
    assert!(!*second.paused.borrow());
    tasks.command(Pause(1, false));
    assert!(!*first.paused.borrow());
    let (a, mut answer_a) = prompt(&mut tasks, 1, "Send?");
    let (_, mut answer_b) = prompt(&mut tasks, 2, "Share?");
    let (_, mut answer_c) = prompt(&mut tasks, 3, "Delete?");
    tasks.command(StopTask(a));
    assert!(first.cancel.is_cancelled());
    assert_eq!(answer_a.try_recv(), Ok(false));
    assert!(!second.cancel.is_cancelled());
    assert!(!tasks.has_room(&settings)); // Cancellation cleanup is still active.
    tasks.remove(1);
    assert!(tasks.has_room(&settings));
    tasks.cancel_all();
    assert!(second.cancel.is_cancelled() && third.cancel.is_cancelled());
    assert_eq!(answer_b.try_recv(), Ok(false));
    assert_eq!(answer_c.try_recv(), Ok(false));
}

#[derive(Default)]
struct Display {
    states: Mutex<Vec<PillState>>,
    history_changes: Mutex<usize>,
}

impl Overlay for Display {
    fn set(&self, state: PillState) {
        self.states.lock().unwrap().push(state);
    }
    fn history_changed(&self) {
        *self.history_changes.lock().unwrap() += 1;
    }
    fn cursor_to(&self, _: i64, _: i64) {
        panic!("background cursor escaped");
    }
}

struct TraceDir(std::path::PathBuf);

impl TraceDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(HistoryEntry::new_id());
        crate::storage::events::TRACE_DIR.set(Some(dir.clone()));
        Self(dir)
    }
}

impl Drop for TraceDir {
    fn drop(&mut self) {
        crate::storage::events::TRACE_DIR.set(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn request_traces_follow_their_own_history_rows_after_reopening() {
    use crate::trace::{self, Intent, Route};
    let dir = TraceDir::new();
    let file = dir.0.join("history.jsonl");
    let mut s = session(Arc::new(Display::default()), HistoryStore::at(&file));
    let cases = [
        (
            "What's the uptime on my machine",
            Route::Native,
            Status::Completed,
        ),
        (
            "Check CPU usage and memory usage",
            Route::Native,
            Status::Completed,
        ),
        (
            "Open Notepad and check my fan speed",
            Route::Clarify,
            Status::Clarification,
        ),
        ("Split this window left", Route::Native, Status::Blocked),
    ];
    for (text, _, _) in cases {
        s.start(text.into(), WindowContext::unknown(), Instant::now(), None);
    }
    tokio::time::timeout(Duration::from_secs(8), async {
        while !s.tasks.is_empty() {
            let (run, event) = s.tasks.next(&s.deps).await;
            s.tasks.event(run, event, &s.deps);
        }
    })
    .await
    .unwrap();
    drop(s);
    let rows = HistoryStore::<HistoryEntry>::at(file).list();
    let traces = trace::list().unwrap();
    assert_eq!((rows.len(), traces.len()), (cases.len(), cases.len()));
    for (text, route, status) in cases {
        let row = rows.iter().find(|h| h.transcript == text).unwrap();
        let receipt = traces.iter().find(|t| t.id == row.id).unwrap();
        assert_eq!(
            (receipt.route, receipt.status),
            (route, status),
            "{text}: {receipt:?}"
        );
        assert_eq!(
            (receipt.provider_calls, receipt.provider_cost),
            (0, Some(0.0))
        );
        if status == Status::Completed {
            assert_eq!(receipt.verification, Verification::Read);
            assert!(receipt.timing.first_action_ms.is_some());
            if text.starts_with("Check") {
                assert_eq!(receipt.intents, [Intent::Cpu, Intent::Memory]);
            } else {
                assert_eq!(receipt.intents, [Intent::Uptime]);
                assert!(row.summary.contains("Uptime:"));
            }
        } else if route == Route::Clarify {
            assert_eq!(receipt.verification, Verification::NotRun);
            assert!(receipt.report.attempts.is_empty());
        } else {
            assert_ne!(receipt.verification, Verification::Read);
        }
    }
}

#[test]
fn activation_belongs_to_the_start_not_the_stop() {
    use crate::trace::{Activation, Input, Surface};
    let dir = TraceDir::new();
    let mut s = session(
        Arc::new(Display::default()),
        HistoryStore::at(dir.0.join("history.jsonl")),
    );
    s.deps.settings.write().unwrap().tap_to_talk = false;
    for source in [Source::Home, Source::Pill] {
        s.start_from_surface(source, None);
        s.hotkey(HotkeyEvent::Down(Talk::Command), None);
        s.input(mic::Input::Final(Ok(None)));
    }
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    s.command(StopListening);
    s.input(mic::Input::Final(Ok(None)));
    s.deps.settings.write().unwrap().tap_to_talk = true;
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    s.command(StopListening);
    s.input(mic::Input::Final(Ok(None)));
    let traces = crate::trace::list().unwrap();
    let origins: Vec<_> = traces
        .iter()
        .map(|t| {
            let o = t.origin.unwrap();
            assert_eq!(o.input, Input::Voice);
            (o.surface, o.activation)
        })
        .collect();
    assert_eq!(
        origins,
        [
            (Surface::Shortcut, Activation::Toggle),
            (Surface::Shortcut, Activation::DoubleTap),
            (Surface::MercuryPill, Activation::Click),
            (Surface::Home, Activation::Click),
        ]
    );
}

#[test]
fn silence_and_cancel_have_diagnostics_but_no_history_or_words() {
    let dir = TraceDir::new();
    let mut s = session(
        Arc::new(Display::default()),
        HistoryStore::at(dir.0.join("history.jsonl")),
    );
    s.start_from_surface(Source::Pill, None);
    s.command(StopListening);
    s.input(mic::Input::Final(Ok(None)));
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    s.input(mic::Input::Update(VoiceUpdate::Partial(
        "private words".into(),
    )));
    s.hotkey(HotkeyEvent::Cancel, None);
    let traces = crate::trace::list().unwrap();
    assert_eq!(traces.len(), 2);
    assert_eq!(
        (traces[0].source, traces[0].status),
        (Source::Shortcut, Status::Cancelled)
    );
    assert_eq!(
        (traces[1].source, traces[1].status),
        (Source::Pill, Status::Silent)
    );
    assert_eq!(
        traces[0].origin.unwrap().activation,
        crate::trace::Activation::Hold
    );
    assert!(traces[0].timing.first_partial_ms.is_some());
    assert!(traces[1].timing.first_partial_ms.is_none());
    assert!(!serde_json::to_string(&traces).unwrap().contains("private"));
    assert!(s.deps.history.list().is_empty() && s.deps.dictations.list().is_empty());
}

fn desktop_request() -> Request {
    Request::new(Instant::now(), Source::Desktop)
}

fn session(overlay: Arc<Display>, history: HistoryStore) -> Session {
    let settings = Settings::default();
    let deps = SessionDeps {
        voice: Arc::new(LocalVoiceEngine::new(None)),
        overlay,
        model: Arc::new(RwLock::new(None)),
        tools: Arc::new(ToolRegistry::empty()),
        gate: Arc::new(DefaultGate::from_settings(&settings)),
        settings: Arc::new(RwLock::new(settings)),
        artifacts: Arc::new(Mutex::new(DevArtifacts::default())),
        history: Arc::new(history),
        dictations: Arc::new(DictationStore::at(
            std::env::temp_dir().join(format!("{}-dictations.jsonl", HistoryEntry::new_id())),
        )),
    };
    Session {
        deps,
        mic: mic::Mic::default(),
        voice_paused: false,
        #[cfg(target_os = "macos")]
        machine_target: false,
        preview: None,
        tasks: Tasks::default(),
        answers: Default::default(),
        updates: mpsc::unbounded_channel().0,
        notice: None,
    }
}

#[cfg(target_os = "macos")]
#[test]
fn machines_review_keeps_explicit_dictation_verbatim_and_blocks_local_shortcuts() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    s.command(MachineTarget(true));
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    s.start_from_surface(Source::Pill, None);
    assert!(!s.mic.busy());
    let (result, mut review) = oneshot::channel();
    s.command(MachineSpeech { result });
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Listening {
            locked: true,
            command: true,
            ..
        })
    ));
    s.command(StopListening);
    assert!(!s.mic.recording());
    let text = "Haste, dictate cancel";
    s.input(mic::Input::MachineFinal(Ok(StopOutcome::Transcript(
        text.into(),
    ))));
    assert_eq!(review.try_recv().unwrap().unwrap(), text);
    assert!(!s.mic.busy());
    assert!(s.tasks.is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn machines_cancel_during_recognition_discards_the_review() {
    let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
    let (result, mut review) = oneshot::channel();
    s.command(MachineSpeech { result });
    s.command(StopListening);
    s.command(Cancel);
    assert!(review.try_recv().unwrap().is_err());
    assert!(!s.mic.owns_pill());
}
#[test]
fn voice_setup_cannot_take_the_microphone_from_a_pending_approval() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    let worker = attach(&mut s.tasks, "Review");
    let (_, mut answer) = prompt(&mut s.tasks, 1, "Post?");
    for mode in [MicrophoneMode::Level, MicrophoneMode::Compare] {
        let (done, mut result) = oneshot::channel();
        s.command(TestMicrophone(mode, done));
        assert!(result.try_recv().unwrap().is_err());
    }
    assert!(overlay.states.lock().unwrap().is_empty());
    assert!(!worker.cancel.is_cancelled());
    assert!(matches!(
        answer.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
}

#[test]
fn pausing_stops_preview_and_refuses_both_microphone_tests() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    let (stop, stopped) = std::sync::mpsc::channel();
    s.preview = Some(mic_test::MicTest {
        levels: mpsc::channel(2).1,
        _stop: stop,
    });
    s.command(PauseVoice(true));
    assert_eq!(
        stopped.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    );
    for mode in [MicrophoneMode::Level, MicrophoneMode::Compare] {
        let (done, mut result) = oneshot::channel();
        s.command(TestMicrophone(mode, done));
        assert!(result
            .try_recv()
            .unwrap()
            .unwrap_err()
            .message
            .contains("Resume Haste"));
    }
    assert!(matches!(
        overlay.states.lock().unwrap().as_slice(),
        [PillState::Idle]
    ));
}

#[cfg(windows)]
#[test]
fn pointing_only_lasts_for_the_physical_command_hold() {
    for end in [
        HotkeyEvent::Up(Talk::Command),
        HotkeyEvent::Discard(Talk::Command),
        HotkeyEvent::Cancel,
        HotkeyEvent::Kill,
    ] {
        let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
        s.deps.settings.write().unwrap().tap_to_talk = false;
        s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
        assert!(!s.mic.command_held());
        s.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
        assert!(s.mic.command_held());
        s.hotkey(end, None);
        assert!(!s.mic.command_held());
    }

    let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    assert!(s.mic.command_held());
    s.command(PauseVoice(true));
    assert!(!s.mic.command_held());
    s.command(PauseVoice(false));
    s.deps.settings.write().unwrap().tap_to_talk = true;
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    assert!(s.mic.listening() && !s.mic.command_held());
}

#[test]
fn command_promotion_hides_live_words_and_escape_only_cancels_recording() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    let worker = attach(&mut s.tasks, "Review");
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    s.input(mic::Input::Update(VoiceUpdate::Partial("open".into())));
    assert!(matches!(overlay.states.lock().unwrap().last(),
        Some(PillState::Listening { command: false, partial, .. }) if partial == "open"));
    s.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    s.input(mic::Input::Update(VoiceUpdate::Partial(
        "open Spotify".into(),
    )));
    assert!(matches!(overlay.states.lock().unwrap().last(),
        Some(PillState::Listening { command: true, partial, .. }) if partial.is_empty()));
    s.hotkey(HotkeyEvent::Cancel, None);
    s.hotkey(HotkeyEvent::Up(Talk::Command), None);
    assert!(!s.mic.owns_pill() && !worker.cancel.is_cancelled());
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Listening { command: false, .. })
    ));
    s.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    s.hotkey(HotkeyEvent::Discard(Talk::Command), None);
    assert!(!s.mic.owns_pill() && !worker.cancel.is_cancelled());
}

#[test]
fn live_words_are_literal_and_never_preview_commands_or_hidden_text() {
    for (talk, hide, speech, expected) in [
        (
            Talk::Dictation,
            false,
            "Haste, open Spotify",
            "Haste, open Spotify",
        ),
        (Talk::Dictation, false, "Dictate yes", "Dictate yes"),
        (Talk::Dictation, true, "private words", ""),
        (Talk::Command, false, "What time is it?", ""),
    ] {
        let command = talk == Talk::Command;
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        if hide {
            s.deps.settings.write().unwrap().pill.listening =
                crate::storage::ListeningStyle::Matrix;
        }
        s.hotkey(HotkeyEvent::Down(talk), None);
        s.input(mic::Input::Update(VoiceUpdate::Partial(speech.into())));
        assert!(
            matches!(overlay.states.lock().unwrap().last(),
            Some(PillState::Listening { command: actual, partial, .. })
            if *actual == command && partial == expected),
            "{speech}"
        );
    }
}

#[test]
fn double_tap_locks_the_selected_mode_and_alt_finishes_it() {
    for talk in [Talk::Dictation, Talk::Command] {
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        for _ in 0..2 {
            s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
            if talk == Talk::Command {
                s.hotkey(HotkeyEvent::SoloDown(talk), None);
            }
            s.hotkey(HotkeyEvent::Up(talk), None);
            #[cfg(windows)]
            assert!(!s.mic.command_held());
        }
        assert!(matches!(overlay.states.lock().unwrap().last(),
            Some(PillState::Listening { locked: true, command, .. }) if *command == (talk == Talk::Command)));
        s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
        s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Thinking)
        ));
    }
}

#[test]
fn locked_speech_survives_a_native_option_command_chord_and_escape_discards_it() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    for _ in 0..2 {
        s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
        s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
    }
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    s.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    s.hotkey(HotkeyEvent::Discard(Talk::Command), None);
    assert!(s.mic.listening());
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Listening {
            command: false,
            locked: true,
            ..
        })
    ));
    s.hotkey(HotkeyEvent::Cancel, None);
    assert!(!s.mic.owns_pill());
}

#[test]
fn a_clock_question_without_a_window_uses_neither_provider_nor_task() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    s.start(
        "What time is it?".into(),
        WindowContext::unknown(),
        Instant::now(),
        None,
    );
    assert!(matches!(overlay.states.lock().unwrap().last(),
        Some(PillState::Reply { text }) if text.contains(':') || text.contains("only available")));
    assert!(s.tasks.is_empty() && !s.answers.busy());
}

#[test]
fn pill_clicks_lock_and_submit_without_changing_the_shortcut_gesture() {
    for tap in [false, true] {
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        s.deps.settings.write().unwrap().tap_to_talk = tap;
        s.command(PauseVoice(true));
        s.start_from_surface(Source::Pill, None);
        assert!(!s.mic.owns_pill());
        s.command(PauseVoice(false));
        s.start_from_surface(Source::Pill, None);
        s.start_from_surface(Source::Pill, None);
        s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
        assert!(s.mic.listening() && s.mic.deadline().is_none());
        #[cfg(windows)]
        assert!(!s.mic.command_held());
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Listening { locked: true, .. })
        ));
        s.command(StopListening);
        s.command(StopListening);
        assert!(!s.mic.listening());
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Thinking)
        ));
        assert_eq!(s.deps.settings.read().unwrap().tap_to_talk, tap);
    }
}

#[test]
fn shortcut_can_submit_a_pill_recording_but_click_cannot_submit_a_hold() {
    let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
    s.start_from_surface(Source::Pill, None);
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    assert!(!s.mic.listening());

    let mut held = session(Arc::new(Display::default()), HistoryStore::default_store());
    held.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    held.command(StopListening);
    assert!(held.mic.listening());
}

#[test]
fn pause_drops_hands_free_speech_but_keeps_approvals_controls_and_kill() {
    let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::at(&path));
    s.deps.settings.write().unwrap().tap_to_talk = true;
    let worker = attach(&mut s.tasks, "Review");
    let (id, mut decision) = prompt(&mut s.tasks, 1, "Post?");
    s.command(SteerTask(id));
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    s.hotkey(HotkeyEvent::Up(Talk::Command), None);
    // A normal chord discard here would keep the hands-free recording alive.
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    assert!(s.mic.listening());
    s.command(PauseVoice(true));
    assert!(!s.mic.owns_pill());
    assert!(s.mic.deadline().is_none());
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::NeedsApproval { .. })
    ));
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    assert!(!s.mic.owns_pill());
    s.hotkey(HotkeyEvent::PasteLast, None);
    assert!(!s.mic.owns_pill() && !path.exists());
    assert!(!worker.cancel.is_cancelled());
    s.command(Decide(id, true));
    assert_eq!(decision.try_recv(), Ok(true));
    let (_, mut next) = prompt(&mut s.tasks, 1, "Send?");
    s.hotkey(HotkeyEvent::Kill, None);
    assert!(worker.cancel.is_cancelled());
    assert_eq!(next.try_recv(), Ok(false));
}

#[test]
fn pause_preserves_submitted_voice_and_resume_accepts_a_fresh_press() {
    let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
    s.deps.settings.write().unwrap().tap_to_talk = false;
    let _worker = attach(&mut s.tasks, "Review");
    let (id, mut decision) = prompt(&mut s.tasks, 1, "Post?");
    s.command(SteerTask(id));
    s.hotkey(HotkeyEvent::Down(Talk::Command), None);
    s.hotkey(HotkeyEvent::Up(Talk::Command), None);
    s.command(PauseVoice(true));
    assert!(s.mic.owns_pill() && !s.mic.listening());
    s.input(mic::Input::Final(Ok(Some(mic::Spoken::Request(
        "yes".into(),
        None,
    )))));
    assert_eq!(decision.try_recv(), Ok(true));
    s.command(SteerTask(id));
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    s.command(PauseVoice(false));
    s.hotkey(HotkeyEvent::Up(Talk::Dictation), None);
    assert!(!s.mic.busy());
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    assert!(s.mic.listening());
}

#[tokio::test]
async fn an_unresponsive_editor_does_not_delay_addressed_questions_or_steering() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    let mut worker = attach(&mut s.tasks, "Review page");
    for (text, steer) in [
        ("Haste, what are you doing?", false),
        ("check the archive instead", true),
    ] {
        if steer {
            s.command(SteerTask(1));
        }
        s.hotkey(HotkeyEvent::Down(Talk::Command), None);
        let origin = mic::Origin {
            window: (!steer).then(WindowContext::unknown),
            field: mic::Probe::Checking(tokio::spawn(std::future::pending())),
        };
        let result = origin
            .resolve(
                StopOutcome::Transcript(text.into()),
                if steer {
                    mic::Route::Reply
                } else {
                    mic::Route::Command
                },
            )
            .await;
        s.input(mic::Input::Final(result));
        assert!(!s.mic.owns_pill());
        if !steer {
            assert!(matches!(
                overlay.states.lock().unwrap().last(),
                Some(PillState::Answer { text }) if text.contains("Review page")
            ));
        }
    }
    assert!(
        matches!(worker.steer.try_recv(), Ok(SteerMsg::Steer(s)) if s == "check the archive instead")
    );
}

#[tokio::test]
async fn unresolved_editor_saves_one_draft_without_starting_work_or_answering_an_approval() {
    let _dir = TraceDir::new();
    let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
    let mut s = session(Arc::new(Display::default()), HistoryStore::at(&path));
    let mut worker = attach(&mut s.tasks, "Review");
    let (_, mut decision) = prompt(&mut s.tasks, 1, "Send?");
    s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
    let origin = mic::Origin {
        window: Some(WindowContext::unknown()),
        field: mic::Probe::Checking(tokio::spawn(async {
            Err(Error::new(context::UNCERTAIN_EDITOR))
        })),
    };
    let result = origin
        .resolve(
            StopOutcome::Transcript("Review the changes".into()),
            mic::Route::Dictation,
        )
        .await;
    s.input(mic::Input::Final(result));
    let saved = s.deps.dictations.list();
    s.deps.dictations.clear().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "Review the changes");
    let traces = crate::trace::list().unwrap();
    assert_eq!(traces[0].id, saved[0].id);
    assert_eq!(traces[0].status, Status::Unplaced);
    assert_eq!(traces[0].provider_calls, 0);
    assert!(!serde_json::to_string(&traces)
        .unwrap()
        .contains(&saved[0].text));
    assert!(!saved[0].inserted);
    assert!(s.notice.is_some());
    s.command(DismissError);
    assert!(s.notice.is_none());
    assert!(!path.exists() && !s.answers.busy());
    assert_eq!(s.tasks.live.len(), 1);
    assert!(worker.steer.try_recv().is_err());
    assert!(matches!(
        decision.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn failed_dictation_is_never_a_task_steering_message_or_approval() {
    let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::at(&path));
    let mut worker = attach(&mut s.tasks, "Review");
    let (id, mut decision) = prompt(&mut s.tasks, 1, "Send?");
    for (text, steer) in [
        ("Dictation test.", false),
        ("What is a mutex?", false),
        ("Open Spotify", false),
        ("Dictate open Spotify", false),
        ("Dictate yes", true),
        ("Dictate", true),
    ] {
        if steer {
            s.command(SteerTask(id));
        }
        s.hotkey(HotkeyEvent::Down(Talk::Dictation), None);
        let origin = mic::Origin {
            window: (!steer).then(WindowContext::unknown),
            field: mic::Probe::Checking(tokio::spawn(async { Err(Error::new("Protected field")) })),
        };
        s.input(mic::Input::Final(
            origin
                .resolve(StopOutcome::Transcript(text.into()), mic::Route::Dictation)
                .await,
        ));
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Error { message }) if message.contains("Protected field")
        ));
        assert!(matches!(
            decision.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        assert!(worker.steer.try_recv().is_err());
        assert!(!s.answers.busy());
    }
    assert!(!path.exists(), "dictation problems are not tasks");
}

#[test]
fn casual_speech_needs_neither_provider_nor_task_slot() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    for phrase in ["Hi!", "Testing.", "What can you do?"] {
        s.start(
            phrase.into(),
            WindowContext::unknown(),
            Instant::now(),
            None,
        );
    }
    assert!(s.tasks.is_empty() && !s.answers.busy());
    assert!(matches!(
        overlay.states.lock().unwrap().as_slice(),
        [
            PillState::Reply { .. },
            PillState::Reply { .. },
            PillState::Discover
        ]
    ));

    let worker = attach(&mut s.tasks, "Review page");
    let (_, mut decision) = prompt(&mut s.tasks, 1, "Send?");
    s.route_speech("What are you doing?".into(), desktop_request());
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Answer { text }) if text.contains("Review page") && text.contains("approval")
    ));
    assert!(matches!(
        decision.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    assert!(!worker.cancel.is_cancelled());
    assert_eq!(
        s.route_speech("Hi, open Spotify".into(), desktop_request())
            .map(|(s, _)| s)
            .as_deref(),
        Some("open Spotify")
    );
}

#[tokio::test]
async fn follow_ups_share_answers_but_not_tools_window_context_or_other_providers() {
    let _dir = TraceDir::new();
    use crate::agent::model::{ChatMessage, ChatStream, StreamEvent, ToolSpec};
    use futures_util::future::BoxFuture;

    #[derive(Default)]
    struct Provider(Mutex<Vec<Vec<ChatMessage>>>);
    impl ModelClient for Provider {
        fn model_id(&self) -> &str {
            "test"
        }

        fn chat_stream(
            &self,
            messages: Vec<ChatMessage>,
            tools: Vec<ToolSpec>,
        ) -> BoxFuture<'_, Result<ChatStream>> {
            assert!(tools.is_empty());
            self.0.lock().unwrap().push(messages);
            let events = [
                Ok(StreamEvent::Text("Rust checks ".into())),
                Ok(StreamEvent::Text("ownership.".into())),
                Ok(StreamEvent::Finish("completed".into())),
            ];
            let stream: ChatStream = Box::pin(futures_util::stream::iter(events));
            Box::pin(async move { Ok(stream) })
        }
    }

    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    let first = Arc::new(Provider::default());
    *s.deps.model.write().unwrap() = Some(first.clone());
    let question = "What's the difference between Rust and Go?";
    for text in [question, "Why?"] {
        s.start(text.into(), WindowContext::unknown(), Instant::now(), None);
        assert!(s.tasks.is_empty() && s.answers.busy());
        let turn = s.answers.next().await;
        let state = s.answers.finish(turn, &s.deps);
        s.respond(state);
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Answer { text }) if text == "Rust checks ownership."
        ));
    }
    {
        let calls = first.0.lock().unwrap();
        let history: Vec<_> = calls[1][1..].iter().map(|m| m.content.as_deref()).collect();
        assert_eq!(
            history,
            [Some(question), Some("Rust checks ownership."), Some("Why?")]
        );
    }
    let second = Arc::new(Provider::default());
    *s.deps.model.write().unwrap() = Some(second.clone());
    s.route_speech("What is a mutex?".into(), desktop_request());
    assert!(s.answers.busy());
    let turn = s.answers.next().await;
    s.answers.finish(turn, &s.deps);
    assert_eq!(second.0.lock().unwrap()[0].len(), 2);
    let traces = crate::trace::list().unwrap();
    assert_eq!(traces.len(), 3);
    for trace in traces {
        assert_eq!(trace.route, crate::trace::Route::Question);
        assert_eq!(
            (
                trace.agent_calls(),
                trace.provider_calls,
                trace.provider_cost
            ),
            (0, 1, None)
        );
        assert!(!serde_json::to_string(&trace).unwrap().contains("Rust"));
    }
    s.route_speech("Explain that further".into(), desktop_request());
    assert!(s.answers.busy());
    s.hotkey(HotkeyEvent::SoloDown(Talk::Dictation), None);
    assert!(!s.answers.busy());
}

#[test]
fn an_active_mic_owns_the_pill_across_selection_task_end_and_new_approval() {
    let overlay = Arc::new(Display::default());
    let mut session = session(overlay.clone(), HistoryStore::default_store());
    let _one = attach(&mut session.tasks, "one");
    let _two = attach(&mut session.tasks, "two");
    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    session.input(mic::Input::Update(VoiceUpdate::Partial(
        "still talking".into(),
    )));
    let (id, mut decision) = prompt(&mut session.tasks, 2, "Post?");
    session.command(Select(id));
    session.tasks.remove(1);
    session.refresh(Some(PillState::Cancelled));
    assert!(
        matches!(overlay.states.lock().unwrap().last(), Some(PillState::Listening { command: true, partial, .. }) if partial.is_empty())
    );
    session.hotkey(HotkeyEvent::Discard(Talk::Command), None);
    assert!(
        matches!(overlay.states.lock().unwrap().last(), Some(PillState::NeedsApproval { action }) if action == "Post?")
    );
    assert!(matches!(
        decision.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));

    session.command(SteerTask(id));
    session.hotkey(HotkeyEvent::Down(Talk::Command), None);
    assert!(session.tasks.armed.is_none());
    session.kill();
    assert_eq!(decision.try_recv(), Ok(false));
}

#[cfg(target_os = "macos")]
#[test]
fn listener_loss_discards_pending_speech_but_not_work_or_submitted_speech() {
    for (tap, released) in [(false, false), (true, true), (false, true)] {
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        s.deps.settings.write().unwrap().tap_to_talk = tap;
        let worker = attach(&mut s.tasks, "Review");
        let (id, mut answer) = prompt(&mut s.tasks, 1, "Post?");
        s.command(SteerTask(id));
        s.hotkey(HotkeyEvent::Down(Talk::Command), None);
        if released {
            s.hotkey(HotkeyEvent::Up(Talk::Command), None);
        }
        s.hotkey(HotkeyEvent::Unavailable, None);
        assert!(!worker.cancel.is_cancelled());
        assert!(matches!(
            answer.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        let states = overlay.states.lock().unwrap();
        if released && !tap {
            assert!(matches!(states.last(), Some(PillState::Thinking)));
            assert!(s.mic.owns_pill());
        } else {
            assert!(matches!(
                states.last(),
                Some(PillState::NeedsApproval { .. })
            ));
            assert!(!s.mic.owns_pill());
        }
    }
}

#[test]
fn voice_failures_stay_out_of_history_even_after_recognition() {
    let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
    let overlay = Arc::new(Display::default());
    let mut session = session(overlay.clone(), HistoryStore::at(&path));
    let _worker = attach(&mut session.tasks, "secret task");
    session.deps.settings.write().unwrap().max_tasks = 1;
    let private = || Error::with_fix("secret field value", "secret device path");
    for failure in [
        Failure::Activation(private()),
        Failure::Access(private()),
        Failure::Field(private()),
        Failure::Recognition(private()),
        Failure::Delivery(private()),
    ] {
        assert!(!failure.summary().contains("secret"));
        session.command(SteerTask(1));
        session.hotkey(HotkeyEvent::Down(Talk::Command), None);
        session.input(mic::Input::Update(VoiceUpdate::Partial(
            "secret words".into(),
        )));
        session.input(mic::Input::Final(Err(failure)));
    }

    session.hotkey(HotkeyEvent::Down(Talk::Command), None);
    session.input(mic::Input::Final(Ok(Some(mic::Spoken::Request(
        "secret speech".into(),
        Some(WindowContext {
            title: "secret title".into(),
            process_name: "secret app".into(),
            ..WindowContext::unknown()
        }),
    )))));
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Error { message }) if message.contains("stop a task")
    ));
    assert!(!path.exists());
    assert_eq!(*overlay.history_changes.lock().unwrap(), 0);
}

#[test]
fn failed_history_write_does_not_notify_home() {
    let overlay = Arc::new(Display::default());
    // A directory cannot be opened as an append-only history file.
    let s = session(overlay.clone(), HistoryStore::at(std::env::temp_dir()));
    let entry = HistoryEntry {
        id: HistoryEntry::new_id(),
        timestamp_unix_ms: now_unix_ms(),
        transcript: "one".into(),
        target_window: String::new(),
        model: String::new(),
        status: "done".into(),
        summary: String::new(),
        duration_ms: 0,
        first_action_ms: None,
        steps: Vec::new(),
        artifacts: DevArtifacts::default(),
    };
    assert!(s.deps.append_history(&entry).is_err());
    assert_eq!(*overlay.history_changes.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_fast_denial_waits_for_a_confirmed_modifier_not_a_discarded_chord() {
    let overlay = Arc::new(Display::default());
    let mut session = session(overlay.clone(), HistoryStore::default_store());
    let _worker = attach(&mut session.tasks, "one");
    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    let denial = || mic::Input::Final(Err(Failure::Access(Error::new("protected"))));
    session.input(denial());
    session.hotkey(HotkeyEvent::Discard(Talk::Command), None);
    assert!(session.notice.is_none());

    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::SoloDown(Talk::Command), None);
    session.input(denial());
    session.hotkey(HotkeyEvent::Up(Talk::Command), None);
    while session.mic.busy() {
        let event = session.mic.next().await;
        session.input(event);
    }
    assert!(session.notice.is_some());
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Error { message }) if message.contains("protected")
    ));
}

#[tokio::test]
async fn interrupted_runs_keep_their_own_steps_and_artifacts_even_if_a_worker_exits() {
    let mut tasks = Tasks::default();
    let one = attach(&mut tasks, "one");
    let two = attach(&mut tasks, "two");
    tasks.live[0]
        .artifacts
        .lock()
        .unwrap()
        .console_errors
        .push("first only".into());
    tasks.live[0]
        .artifacts
        .lock()
        .unwrap()
        .report
        .attempts
        .push(crate::storage::events::Attempt {
            action: "launch_app".into(),
            strategy: "launcher".into(),
            requested: 1,
            ms: 52,
            code: "denied".into(),
            ..Default::default()
        });
    tasks.live[1]
        .artifacts
        .lock()
        .unwrap()
        .console_errors
        .push("second only".into());
    two.events
        .send(RunEvent::Finished {
            outcome: RunOutcome::Cancelled,
            steps: vec!["inspect".into()],
            first_action: Some(tasks.live[1].started_at + Duration::from_millis(37)),
        })
        .unwrap();
    let path = std::env::temp_dir().join(format!(
        "haste-interrupted-runs-{}-{}.jsonl",
        std::process::id(),
        now_unix_ms()
    ));
    let overlay = Arc::new(Display::default());
    let deps = session(overlay.clone(), HistoryStore::at(&path)).deps;
    let (id, event) = tasks.next(&deps).await;
    assert!(tasks.event(id, event, &deps).is_none());
    assert_eq!(*overlay.history_changes.lock().unwrap(), 1);
    drop(one);
    let (id, event) = tasks.next(&deps).await;
    assert!(matches!(
        tasks.event(id, event, &deps),
        Some(PillState::Error { message }) if message.contains("launcher") && message.contains("denied")
    ));
    assert_eq!(*overlay.history_changes.lock().unwrap(), 2);
    let entries = deps.history.list();
    std::fs::remove_file(path).unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].id, entries[1].id);
    assert_eq!(entries[0].transcript, "one");
    assert_eq!(entries[0].artifacts.console_errors, ["first only"]);
    assert_eq!(entries[1].transcript, "two");
    assert_eq!(entries[1].status, "cancelled");
    assert_eq!(entries[0].first_action_ms, None);
    assert_eq!(entries[1].first_action_ms, Some(37));
    assert_eq!(entries[1].steps, ["inspect"]);
    assert_eq!(entries[1].artifacts.console_errors, ["second only"]);
}

#[test]
fn history_never_serializes_clipboard_payloads_in_metadata_or_artifacts() {
    for name in ["clipboard_read", "clipboard_write"] {
        let mut tasks = Tasks::default();
        let _worker = attach(&mut tasks, "private-payload");
        let task = tasks.remove(1).unwrap();
        task.artifacts
            .lock()
            .unwrap()
            .console_errors
            .push("private-payload".into());
        let entry = task.into_entry(
            RunOutcome::Error {
                message: "private-payload".into(),
            },
            vec![format!("Denied: {name}: private-payload")],
            None,
        );
        assert!(!serde_json::to_string(&entry)
            .unwrap()
            .contains("private-payload"));
    }
}

#[test]
fn pre_dispatch_cancellation_redacts_a_compound_clipboard_command() {
    let mut tasks = Tasks::default();
    let _worker = attach(
        &mut tasks,
        "open notes then copy private-payload to ClipBoard",
    );
    assert_eq!(tasks.views()[0].title, "Clipboard action");
    let entry = tasks
        .remove(1)
        .unwrap()
        .into_entry(RunOutcome::Cancelled, vec![], None);
    assert!(!serde_json::to_string(&entry)
        .unwrap()
        .contains("private-payload"));
}
