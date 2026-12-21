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
        id,
        transcript: (!mentions_clipboard(transcript)).then(|| transcript.into()),
        target_window: format!("{transcript} window"),
        model: "Local command".into(),
        started_at: Instant::now(),
        voice_warm: None,
        artifacts: Arc::new(Mutex::new(DevArtifacts::default())),
        steer: tx,
        pause,
        cancel: cancel.clone(),
        events: rx,
        approval: None,
        #[cfg(target_os = "macos")]
        phone: None,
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
    tasks.ask(run, action.into(), respond);
    let id = tasks.live.iter().find(|t| t.run == run).unwrap().id;
    (id, decision)
}

#[cfg(target_os = "macos")]
mod iphone {
    use super::*;
    use futures_util::FutureExt;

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
            assert!(s.route_speech(spoken.into()).is_none());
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
    async fn approval_is_per_request_and_never_substitutes_for_tool_approval() {
        let (mut s, path) = desktop();
        let text = "Close the last two tabs in Brave";
        let (request, client) = request(text);
        s.tasks.remote(&s.deps, &s.updates, request, |_| {
            Ok(WindowContext::unknown())
        });
        let view = s.tasks.views().pop().unwrap();
        let prompt = view.approval.unwrap();
        assert!(prompt.contains("iPhone") && prompt.contains(text));
        s.command(Approve(true));
        assert!(s.tasks.next(&s.deps).now_or_never().is_none());
        assert!(*client.approval.borrow());
        s.command(Decide(view.id, true));
        assert!(!*client.approval.borrow());
        assert!(next(&mut s).await.is_none());
        let tool = s.tasks.views().pop().unwrap();
        assert_ne!(view.id, tool.id);
        assert!(tool.approval.unwrap().contains("last 2 tabs"));
        s.command(Decide(view.id, true));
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
                assert!(!tools.is_empty());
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
    let mut settings = Settings::default();
    settings.max_tasks = 3;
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
    };
    Session {
        deps,
        mic: mic::Mic::default(),
        voice_paused: false,
        preview: None,
        tasks: Tasks::default(),
        answers: Default::default(),
        updates: mpsc::unbounded_channel().0,
        notice: None,
    }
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

#[test]
fn pill_clicks_lock_and_submit_without_changing_the_shortcut_gesture() {
    for tap in [false, true] {
        let overlay = Arc::new(Display::default());
        let mut s = session(overlay.clone(), HistoryStore::default_store());
        s.deps.settings.write().unwrap().tap_to_talk = tap;
        s.command(PauseVoice(true));
        s.start_from_pill(None);
        assert!(!s.mic.owns_pill());
        s.command(PauseVoice(false));
        s.start_from_pill(None);
        s.start_from_pill(None);
        s.hotkey(HotkeyEvent::Up(Talk::Agent), None);
        assert!(s.mic.listening() && s.mic.deadline().is_none());
        assert!(matches!(
            overlay.states.lock().unwrap().last(),
            Some(PillState::Listening { locked: true, .. })
        ));
        s.command(StopListening);
        s.command(StopListening);
        assert!(!s.mic.listening());
        assert!(matches!(overlay.states.lock().unwrap().last(), Some(PillState::Thinking)));
        assert_eq!(s.deps.settings.read().unwrap().tap_to_talk, tap);
    }
}

#[test]
fn click_uses_the_smart_shortcut_and_does_not_submit_held_speech() {
    let mut s = session(Arc::new(Display::default()), HistoryStore::default_store());
    s.deps.settings.write().unwrap().activation_behavior = crate::storage::ActivationBehavior::Smart;
    s.start_from_pill(None);
    s.hotkey(HotkeyEvent::Down(Talk::Agent), None);
    assert!(s.mic.listening());
    s.hotkey(HotkeyEvent::Down(Talk::Smart), None);
    assert!(!s.mic.listening());

    let mut held = session(Arc::new(Display::default()), HistoryStore::default_store());
    held.hotkey(HotkeyEvent::Down(Talk::Agent), None);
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
    s.hotkey(HotkeyEvent::Down(Talk::Agent), None);
    s.hotkey(HotkeyEvent::Up(Talk::Agent), None);
    // A normal chord discard here would keep the hands-free recording alive.
    s.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    assert!(s.mic.listening());
    s.command(PauseVoice(true));
    assert!(!s.mic.owns_pill());
    assert!(s.mic.deadline().is_none());
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::NeedsApproval { .. })
    ));
    for key in [Talk::Smart, Talk::Agent, Talk::Dictation] {
        s.hotkey(HotkeyEvent::Down(key), None);
        s.hotkey(HotkeyEvent::Up(key), None);
        s.hotkey(HotkeyEvent::SoloDown(key), None);
        assert!(!s.mic.owns_pill());
    }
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
    let reply = s.tasks.armed.unwrap();
    s.hotkey(HotkeyEvent::Down(Talk::Agent), None);
    s.hotkey(HotkeyEvent::Up(Talk::Agent), None);
    s.command(PauseVoice(true));
    assert!(s.mic.owns_pill() && !s.mic.listening());
    s.input(mic::Input::Final(Ok((
        mic::Route::Reply(reply),
        StopOutcome::Transcript("yes".into()),
    ))));
    assert_eq!(decision.try_recv(), Ok(true));
    s.command(SteerTask(id));
    s.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    s.command(PauseVoice(false));
    s.hotkey(HotkeyEvent::Up(Talk::Agent), None);
    assert!(!s.mic.busy());
    s.hotkey(HotkeyEvent::Down(Talk::Agent), None);
    assert!(s.mic.listening());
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
    s.route_speech("What are you doing?".into());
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
        s.route_speech("Hi, open Spotify".into()).as_deref(),
        Some("open Spotify")
    );
}

#[tokio::test]
async fn follow_ups_share_answers_but_not_tools_window_context_or_other_providers() {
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
    s.route_speech("What is a mutex?".into());
    assert!(s.answers.busy());
    let turn = s.answers.next().await;
    s.answers.finish(turn, &s.deps);
    assert_eq!(second.0.lock().unwrap()[0].len(), 2);
    s.route_speech("Explain that further".into());
    assert!(s.answers.busy());
    s.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    assert!(!s.answers.busy());
}

#[test]
fn an_active_mic_owns_the_pill_across_selection_task_end_and_new_approval() {
    let overlay = Arc::new(Display::default());
    let mut session = session(overlay.clone(), HistoryStore::default_store());
    let _one = attach(&mut session.tasks, "one");
    let _two = attach(&mut session.tasks, "two");
    session.command(SteerTask(1));
    // Explicit steering never probes the foreground; no I/O futures are polled.
    session.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    session.input(mic::Input::Update(VoiceUpdate::Partial(
        "still talking".into(),
    )));
    let (id, mut decision) = prompt(&mut session.tasks, 2, "Post?");
    session.command(Select(id));
    session.tasks.remove(1);
    session.refresh(Some(PillState::Cancelled));
    session.hotkey(HotkeyEvent::Up(Talk::Smart), None);
    assert!(
        matches!(overlay.states.lock().unwrap().last(), Some(PillState::Listening { partial, .. }) if partial == "still talking")
    );
    session.hotkey(HotkeyEvent::Discard(Talk::Agent), None);
    assert!(
        matches!(overlay.states.lock().unwrap().last(), Some(PillState::NeedsApproval { action }) if action == "Post?")
    );
    assert!(matches!(
        decision.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));

    session.command(SteerTask(id));
    for key in [Talk::Smart, Talk::Dictation] {
        session.hotkey(HotkeyEvent::SoloDown(key), None);
        session.hotkey(HotkeyEvent::Discard(key), None);
        assert_eq!(
            session.tasks.armed,
            Some(Reply {
                id,
                answering: true
            })
        );
        assert!(matches!(
            decision.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
    }
    session.hotkey(HotkeyEvent::Down(Talk::Agent), None);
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
        s.hotkey(HotkeyEvent::Down(Talk::Agent), None);
        if released {
            s.hotkey(HotkeyEvent::Up(Talk::Agent), None);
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
fn voice_failures_save_only_the_stage_and_advice_even_after_recognition() {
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
    ] {
        session.command(SteerTask(1));
        session.hotkey(HotkeyEvent::Down(Talk::Agent), None);
        session.input(mic::Input::Update(VoiceUpdate::Partial(
            "secret words".into(),
        )));
        session.input(mic::Input::Final(Err(failure)));
    }

    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::Down(Talk::Agent), None);
    session.input(mic::Input::Final(Ok((
        mic::Route::Task(WindowContext {
            title: "secret title".into(),
            process_name: "secret app".into(),
            ..WindowContext::unknown()
        }),
        StopOutcome::Transcript("secret speech".into()),
    ))));
    assert!(matches!(
        overlay.states.lock().unwrap().last(),
        Some(PillState::Error { message }) if message.contains("stop a task")
    ));
    let entries = session.deps.history.list();
    std::fs::remove_file(path).unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(*overlay.history_changes.lock().unwrap(), 5);
    assert!(entries[0].summary.contains("Task limit"));
    assert!(entries[1].summary.contains("Transcription"));
    assert!(entries[2].summary.contains("text box"));
    assert!(entries[3].summary.contains("allowed app"));
    assert!(entries[4].summary.contains("microphone"));
    for entry in entries {
        assert_eq!(entry.status, "error");
        assert!(entry.transcript.is_empty() && entry.target_window.is_empty());
        assert!(entry.first_action_ms.is_none());
        assert!(!serde_json::to_string(&entry).unwrap().contains("secret"));
    }
}

#[test]
fn failed_history_write_does_not_notify_home() {
    let overlay = Arc::new(Display::default());
    // A directory cannot be opened as an append-only history file.
    let mut s = session(overlay.clone(), HistoryStore::at(std::env::temp_dir()));
    s.error(Failure::NothingToPaste, Instant::now());
    assert_eq!(*overlay.history_changes.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_fast_denial_waits_for_a_confirmed_modifier_not_a_discarded_chord() {
    let path = std::env::temp_dir().join(format!("{}.jsonl", HistoryEntry::new_id()));
    let mut session = session(Arc::new(Display::default()), HistoryStore::at(&path));
    let _worker = attach(&mut session.tasks, "one");
    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    let denial = || mic::Input::Final(Err(Failure::Access(Error::new("protected"))));
    session.input(denial());
    session.hotkey(HotkeyEvent::Discard(Talk::Agent), None);
    assert!(!path.exists());
    assert!(session.notice.is_none());

    session.command(SteerTask(1));
    session.hotkey(HotkeyEvent::SoloDown(Talk::Agent), None);
    session.input(denial());
    session.hotkey(HotkeyEvent::Up(Talk::Agent), None);
    while session.mic.busy() {
        let event = session.mic.next().await;
        session.input(event);
    }
    let entries = session.deps.history.list();
    std::fs::remove_file(path).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].summary.contains("Routing"));
    assert!(session.notice.is_some());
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
