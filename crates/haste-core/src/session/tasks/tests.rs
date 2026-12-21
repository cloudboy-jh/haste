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
struct Display(Mutex<Vec<PillState>>);

impl Overlay for Display {
    fn set(&self, state: PillState) {
        self.0.lock().unwrap().push(state);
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
        tasks: Tasks::default(),
        answers: Default::default(),
        updates: mpsc::unbounded_channel().0,
        notice: None,
    }
}

#[test]
fn casual_speech_needs_neither_provider_nor_task_slot() {
    let overlay = Arc::new(Display::default());
    let mut s = session(overlay.clone(), HistoryStore::default_store());
    for phrase in ["Hi!", "Testing.", "What can you do?"] {
        s.start(phrase.into(), WindowContext::unknown(), Instant::now(), None);
    }
    assert!(s.tasks.is_empty() && !s.answers.busy());
    assert!(matches!(
        overlay.0.lock().unwrap().as_slice(),
        [PillState::Reply { .. }, PillState::Reply { .. }, PillState::Discover]
    ));

    let worker = attach(&mut s.tasks, "Review page");
    let (_, mut decision) = prompt(&mut s.tasks, 1, "Send?");
    s.route_speech("What are you doing?".into());
    assert!(matches!(
        overlay.0.lock().unwrap().last(),
        Some(PillState::Answer { text }) if text.contains("Review page") && text.contains("approval")
    ));
    assert!(matches!(decision.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
    assert!(!worker.cancel.is_cancelled());
    assert_eq!(s.route_speech("Hi, open Spotify".into()).as_deref(), Some("open Spotify"));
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
            overlay.0.lock().unwrap().last(),
            Some(PillState::Answer { text }) if text == "Rust checks ownership."
        ));
    }
    {
        let calls = first.0.lock().unwrap();
        let history: Vec<_> = calls[1][1..].iter().map(|m| m.content.as_deref()).collect();
        assert_eq!(history, [Some(question), Some("Rust checks ownership."), Some("Why?")]);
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
        matches!(overlay.0.lock().unwrap().last(), Some(PillState::Listening { partial, .. }) if partial == "still talking")
    );
    session.hotkey(HotkeyEvent::Discard(Talk::Agent), None);
    assert!(
        matches!(overlay.0.lock().unwrap().last(), Some(PillState::NeedsApproval { action }) if action == "Post?")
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
        overlay.0.lock().unwrap().last(),
        Some(PillState::Error { message }) if message.contains("stop a task")
    ));
    let entries = session.deps.history.list();
    std::fs::remove_file(path).unwrap();
    assert_eq!(entries.len(), 5);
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
    let history = HistoryStore::at(&path);
    let (id, event) = tasks.next().await;
    assert!(tasks.event(id, event, &history).is_none());
    drop(one);
    let (id, event) = tasks.next().await;
    assert!(matches!(
        tasks.event(id, event, &history),
        Some(PillState::Error { message }) if message.contains("launcher") && message.contains("denied")
    ));
    let entries = history.list();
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
